//! Formatting a fragment of text: which runs take the properties, what the rest of each run
//! keeps, where the properties go, and what is refused.

use docxee::{Address, BatchError, Document, Edit, EditError, Format};
use quick_xml::Reader;
use quick_xml::events::Event;

use crate::compare::{self, Status};
use crate::fixture;

fn open(body: &str) -> Document {
    Document::open(fixture::with_body(body, Some(""), "styles.xml")).expect("opens")
}

/// The main part of the document after saving it.
fn saved_main(document: &Document) -> String {
    main_xml(&document.save().expect("saves"))
}

fn main_xml(docx: &[u8]) -> String {
    let bytes = compare::parts(docx)
        .remove("word/document.xml")
        .expect("a main part");
    String::from_utf8(bytes).expect("UTF-8")
}

/// What lies inside the body of a document made by [`fixture::with_body`].
fn body(xml: &str) -> &str {
    let start = xml.find("<w:body>").expect("a body") + "<w:body>".len();
    let end = xml.find("</w:body>").expect("the body ends");
    &xml[start..end]
}

fn parse(text: &str) -> Address {
    text.parse().expect("a valid address")
}

fn bold() -> Format {
    Format::new().bold(true)
}

/// The text of the runs whose own properties turn `property` on (`b`, `i`, `u`,
/// `strike`), in stretches of runs with text that follow one another, as a reader of the
/// saved XML sees them. Only a `w:rPr` that is a run's first child counts, as for Word.
fn formatted(xml: &str, property: &str) -> Vec<String> {
    struct Run {
        on: bool,
        text: String,
        children: usize,
    }
    let property = format!("w:{property}");
    let mut reader = Reader::from_str(xml);
    let mut stack: Vec<String> = Vec::new();
    // Runs open around the current element: a text box inside a run holds runs of its own.
    let mut runs: Vec<Run> = Vec::new();
    let mut in_properties = false;
    let mut stretches = Vec::new();
    let mut stretch: Option<String> = None;
    let mut finish = |run: Run, stretch: &mut Option<String>| {
        if run.text.is_empty() {
            return;
        }
        if run.on {
            stretch.get_or_insert_default().push_str(&run.text);
        } else if let Some(done) = stretch.take() {
            stretches.push(done);
        }
    };
    loop {
        let event = reader.read_event().expect("well-formed XML");
        match &event {
            Event::Start(element) | Event::Empty(element) => {
                let name = element.name().as_ref().to_owned();
                let parent = stack.last().map(String::as_str);
                match (parent, name.as_str()) {
                    (_, "w:r") => {
                        runs.push(Run {
                            on: false,
                            text: String::new(),
                            children: 0,
                        });
                    }
                    (Some("w:r"), child) => {
                        let run = runs.last_mut().expect("inside a run");
                        run.children += 1;
                        match child {
                            "w:rPr" if run.children == 1 => in_properties = true,
                            "w:tab" => run.text.push('\t'),
                            "w:br" | "w:cr" => run.text.push('\n'),
                            "w:noBreakHyphen" => run.text.push('\u{2011}'),
                            _ => {}
                        }
                    }
                    (Some("w:rPr"), child) if in_properties && child == property => {
                        let value = element
                            .try_get_attribute("w:val")
                            .expect("a well-formed attribute")
                            .map(|value| value.value.into_owned());
                        let off: &[&str] = if property == "w:u" {
                            &["none"]
                        } else {
                            &["0", "false", "off"]
                        };
                        runs.last_mut().expect("inside a run").on =
                            value.is_none_or(|value| !off.contains(&value.as_str()));
                    }
                    _ => {}
                }
                if matches!(event, Event::Start(_)) {
                    stack.push(name);
                } else if element.name().as_ref() == "w:r" {
                    finish(runs.pop().expect("a run"), &mut stretch);
                }
            }
            Event::Text(text) => {
                if stack.last().map(String::as_str) == Some("w:t")
                    && stack.iter().rev().nth(1).map(String::as_str) == Some("w:r")
                {
                    let text = text.xml10_content();
                    runs.last_mut().expect("inside a run").text.push_str(&text);
                }
            }
            Event::End(_) => match stack.pop().as_deref() {
                Some("w:r") => finish(runs.pop().expect("a run"), &mut stretch),
                Some("w:rPr") => in_properties = false,
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }
    if let Some(done) = stretch.take() {
        stretches.push(done);
    }
    stretches
}

/// The example of the plan: "operations" in "Prepared by the operations team", a run that
/// Cocoa wrote bold with its properties out of schema order, becomes bold and italic for
/// every script: `w:b` gains `w:bCs` and the italic pair follows it. The rest of the run
/// keeps its formatting in a run of its own, and nothing else in the package changes.
#[test]
fn formatting_a_word_splits_its_run_and_the_rest_keeps_its_formatting() {
    let bytes = fixture::textutil("report-en.docx");
    let mut document = Document::open(bytes.as_slice()).expect("opens");
    let before: Vec<String> = document.blocks().map(|block| block.text().into()).collect();
    document
        .format_text(&parse("p2"), "operations", bold().italic(true))
        .expect("formats");
    let saved = document.save().expect("saves");

    let fonts = r#"<w:rFonts w:ascii="Times" w:hAnsi="Times" w:cs="Times"/><w:sz w:val="24"/><w:sz-cs w:val="24"/>"#;
    let expected = format!(
        concat!(
            r#"<w:r><w:rPr>{fonts}<w:spacing w:val="0"/></w:rPr><w:t xml:space="preserve">Prepared by the </w:t></w:r>"#,
            r#"<w:r><w:rPr>{fonts}<w:b/><w:bCs/><w:i/><w:iCs/><w:spacing w:val="0"/></w:rPr><w:t xml:space="preserve">operations</w:t></w:r>"#,
            r#"<w:r><w:rPr>{fonts}<w:b/><w:spacing w:val="0"/></w:rPr><w:t xml:space="preserve"> team</w:t></w:r>"#,
            r#"<w:r><w:rPr>{fonts}<w:spacing w:val="0"/></w:rPr><w:t xml:space="preserve"> on </w:t></w:r>"#,
        ),
        fonts = fonts
    );
    let (original, edited) = (main_xml(&bytes), main_xml(&saved));
    assert!(edited.contains(&expected), "{edited}");

    // Every other paragraph keeps its bytes, and every other part is copied.
    let paragraphs =
        |xml: &str| -> Vec<String> { xml.split("</w:p>").map(str::to_owned).collect() };
    let (original, edited) = (paragraphs(&original), paragraphs(&edited));
    assert_eq!(original.len(), edited.len());
    for (index, (old, new)) in original.iter().zip(&edited).enumerate() {
        if index != 1 {
            assert_eq!(old, new, "paragraph {index}");
        }
    }
    for (name, status) in compare::compare(&bytes, &saved) {
        if name != "word/document.xml" {
            assert_eq!(status, Status::Same, "{name}");
        }
    }

    let reopened = Document::open(saved).expect("reopens");
    let after: Vec<String> = reopened.blocks().map(|block| block.text().into()).collect();
    assert_eq!(after, before);
}

/// A run without properties gets them as its first child, and a `w:t` cut in three keeps
/// the spaces at its new ends with `xml:space="preserve"`, without which Word drops them.
/// The new runs keep the run's attributes.
#[test]
fn formatting_inside_a_plain_run_makes_three_runs() {
    let mut document =
        open(r#"<w:p><w:r w:rsidR="00A1"><w:t>Delivery is due within 15 days.</w:t></w:r></w:p>"#);
    document
        .format_text(&parse("p1"), "due within", bold())
        .expect("formats");
    let xml = saved_main(&document);
    assert_eq!(
        body(&xml),
        concat!(
            r#"<w:p><w:r w:rsidR="00A1"><w:t xml:space="preserve">Delivery is </w:t></w:r>"#,
            r#"<w:r w:rsidR="00A1"><w:rPr><w:b/><w:bCs/></w:rPr><w:t>due within</w:t></w:r>"#,
            r#"<w:r w:rsidR="00A1"><w:t xml:space="preserve"> 15 days.</w:t></w:r></w:p>"#,
        )
    );
    let reopened = Document::open(document.save().expect("saves")).expect("reopens");
    assert_eq!(reopened.text(), "Delivery is due within 15 days.");
}

/// Each run the fragment covers takes the property and keeps its own; the parts of the
/// first and last runs outside the fragment do not take it.
#[test]
fn a_fragment_across_runs_formats_what_it_covers_and_nothing_more() {
    let mut document = open(concat!(
        r#"<w:p><w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">Read the </w:t></w:r>"#,
        r#"<w:r><w:rPr><w:u w:val="single"/></w:rPr><w:t>full terms</w:t></w:r>"#,
        r#"<w:r><w:rPr><w:i/></w:rPr><w:t xml:space="preserve"> before signing.</w:t></w:r></w:p>"#
    ));
    document
        .format_text(
            &parse("p1"),
            "the full terms before",
            Format::new().strike(true),
        )
        .expect("formats");
    let xml = saved_main(&document);
    assert_eq!(formatted(&xml, "strike"), ["the full terms before"]);
    assert_eq!(formatted(&xml, "b"), ["Read the "]);
    assert_eq!(formatted(&xml, "u"), ["full terms"]);
    assert_eq!(formatted(&xml, "i"), [" before signing."]);
    assert_eq!(document.text(), "Read the full terms before signing.");
}

/// A property the run has is changed in place, a new one goes where the schema orders it
/// (`w:b`, `w:bCs`, `w:iCs`, `w:strike` after `w:rStyle` and before `w:sz` and `w:u`), and
/// an element of another namespace that shares a local name is neither taken for the
/// property nor moved.
#[test]
fn properties_go_where_the_schema_orders_them_and_change_in_place() {
    let mut document = open(concat!(
        r#"<w:p><w:r><w:rPr><w:rStyle w:val="Emphasis"/><x:b x:val="0"/><w:i w:val="false"/>"#,
        r#"<w:sz w:val="20"/><w:u w:val="double" w:color="FF0000"/></w:rPr><w:t>word</w:t></w:r></w:p>"#
    ));
    let format = Format::new()
        .bold(true)
        .italic(true)
        .underline(true)
        .strike(false);
    document
        .format_text(&parse("p1"), "word", format)
        .expect("formats");
    let xml = saved_main(&document);
    assert_eq!(
        body(&xml),
        concat!(
            r#"<w:p><w:r><w:rPr><w:rStyle w:val="Emphasis"/><w:b/><w:bCs/><x:b x:val="0"/><w:i/>"#,
            r#"<w:iCs/><w:strike w:val="0"/><w:sz w:val="20"/>"#,
            r#"<w:u w:val="single" w:color="FF0000"/></w:rPr><w:t>word</w:t></w:r></w:p>"#,
        )
    );
}

/// A property turned off is written off, not removed: removing it would leave the text
/// bold or underlined by its style.
#[test]
fn a_property_turned_off_is_written_off() {
    let mut document = open(concat!(
        r#"<w:p><w:r><w:rPr><w:rStyle w:val="Strong"/><w:u w:val="single"/></w:rPr>"#,
        r#"<w:t>strong words</w:t></w:r></w:p>"#
    ));
    let format = Format::new().bold(false).underline(false);
    document
        .format_text(&parse("p1"), "words", format)
        .expect("formats");
    let xml = saved_main(&document);
    assert_eq!(
        body(&xml),
        concat!(
            r#"<w:p><w:r><w:rPr><w:rStyle w:val="Strong"/><w:u w:val="single"/></w:rPr><w:t xml:space="preserve">strong </w:t></w:r>"#,
            r#"<w:r><w:rPr><w:rStyle w:val="Strong"/><w:b w:val="0"/><w:bCs w:val="0"/><w:u w:val="none"/></w:rPr><w:t>words</w:t></w:r></w:p>"#,
        )
    );
}

/// Word draws one kind of line through text at a time: a strikethrough turned on or off
/// turns off a double strikethrough the run has, which would otherwise keep the text
/// struck through, and adds none where the run has none.
#[test]
fn a_strikethrough_turns_a_double_strikethrough_off() {
    let mut document = open(concat!(
        r#"<w:p><w:r><w:rPr><w:dstrike/></w:rPr><w:t>one</w:t></w:r>"#,
        r#"<w:r><w:rPr><w:dstrike w:val="1"/></w:rPr><w:t>two</w:t></w:r>"#,
        r#"<w:r><w:t>three</w:t></w:r></w:p>"#
    ));
    for (fragment, on) in [("one", false), ("two", true), ("three", true)] {
        document
            .format_text(&parse("p1"), fragment, Format::new().strike(on))
            .expect(fragment);
    }
    let xml = saved_main(&document);
    assert_eq!(
        body(&xml),
        concat!(
            r#"<w:p><w:r><w:rPr><w:strike w:val="0"/><w:dstrike w:val="0"/></w:rPr><w:t>one</w:t></w:r>"#,
            r#"<w:r><w:rPr><w:strike/><w:dstrike w:val="0"/></w:rPr><w:t>two</w:t></w:r>"#,
            r#"<w:r><w:rPr><w:strike/></w:rPr><w:t>three</w:t></w:r></w:p>"#,
        )
    );
}

/// A main part that binds the WordprocessingML namespace only as the default one has no
/// prefix for `w:val`, and an unprefixed `val` is in no namespace, which Word ignores: a
/// property written off declares the prefix.
#[test]
fn a_property_written_off_declares_its_prefix_where_none_is_bound() {
    const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    let bytes = fixture::with_part(
        &fixture::with_body("", Some(""), "styles.xml"),
        "word/document.xml",
        format!(
            r#"<document xmlns="{W}"><body><p><r><rPr><b/></rPr><t>Text</t></r></p></body></document>"#
        )
        .as_bytes(),
    );
    let mut document = Document::open(bytes).expect("opens");
    document
        .format_text(&parse("p1"), "Text", Format::new().bold(false))
        .expect("formats");
    let saved = document.save().expect("saves");
    let main = main_xml(&saved);
    assert!(
        main.contains(&format!(
            r#"<rPr><b xmlns:w="{W}" w:val="0"/><bCs xmlns:w="{W}" w:val="0"/></rPr>"#
        )),
        "{main}"
    );
    let profile = compare::profile(main.as_bytes());
    assert_eq!(
        profile.attributes.get(&format!("{{{W}}}b@{{{W}}}val=0")),
        Some(&1)
    );
    assert_eq!(Document::open(saved).expect("reopens").text(), "Text");
}

/// The fragment's ends are found and cut between characters of any size, so a split
/// never falls inside a character of two, three or four bytes.
#[test]
fn runs_split_between_characters_of_any_size() {
    let mut document = open(r#"<w:p><w:r><w:t>Срок — 15 дней 😀 итого</w:t></w:r></w:p>"#);
    document
        .format_text(&parse("p1"), "— 15 дней 😀", bold())
        .expect("formats");
    let xml = saved_main(&document);
    assert_eq!(formatted(&xml, "b"), ["— 15 дней 😀"]);
    assert_eq!(
        body(&xml),
        concat!(
            r#"<w:p><w:r><w:t xml:space="preserve">Срок </w:t></w:r>"#,
            r#"<w:r><w:rPr><w:b/><w:bCs/></w:rPr><w:t>— 15 дней 😀</w:t></w:r>"#,
            r#"<w:r><w:t xml:space="preserve"> итого</w:t></w:r></w:p>"#,
        )
    );
}

/// Formatting what is formatted already finds every property in place and every run
/// edge where it is: no property is added twice and no empty run is left.
#[test]
fn formatting_the_same_fragment_again_changes_nothing() {
    let mut document = open(
        r#"<w:p><w:r><w:t xml:space="preserve">a </w:t><w:tab/><w:t>bold move</w:t><w:br/><w:t>c</w:t></w:r></w:p>"#,
    );
    let format = Format::new().bold(true).underline(true);
    document
        .format_text(&parse("p1"), "\tbold move\n", format)
        .expect("formats");
    let once = saved_main(&document);
    document
        .format_text(&parse("p1"), "\tbold move\n", format)
        .expect("formats again");
    assert_eq!(saved_main(&document), once);
    assert_eq!(formatted(&once, "b"), ["\tbold move\n"]);
}

/// Formatting moves nothing, so marks that only mark a place and wrappers that only
/// annotate text may lie between the fragment's ends; inside one field result, content
/// control or tracked insertion the edit is allowed as well. Exactly the fragment takes
/// the property, and the text reads as before.
#[test]
fn marks_and_annotations_between_the_ends_are_formatted_across() {
    let word_like = [
        ("p2", "within 15 days of"),
        ("p3", "4"),
        ("p4", "1 760"),
        ("p5", "the full terms before"),
        ("p6", "ACME Ltd"),
        ("p7", "120"),
        ("p8", "may assign this agreement without"),
        ("p9", "line Smithh"),
    ];
    for (address, fragment) in word_like {
        let mut document = Document::open(fixture::word_like()).expect("opens");
        let text = document.block_text(&parse(address));
        document
            .format_text(&parse(address), fragment, Format::new().strike(true))
            .unwrap_or_else(|error| panic!("{address} {fragment:?}: {error}"));
        let saved = document.save().expect("saves");
        assert_eq!(
            formatted(&main_xml(&saved), "strike"),
            [fragment],
            "{address}"
        );
        let reopened = Document::open(saved).expect("reopens");
        assert_eq!(reopened.block_text(&parse(address)), text, "{address}");
    }

    let built = [
        (
            r#"<w:r><w:t>End of intro</w:t><w:br w:type="page"/><w:t>Chapter 1</w:t></w:r>"#,
            "intro\nChapter",
        ),
        (
            r#"<w:r><w:t xml:space="preserve">Fixed </w:t></w:r><w:permStart w:id="1" w:edGrp="everyone"/><w:r><w:t>editable</w:t></w:r><w:permEnd w:id="1"/>"#,
            "Fixed editable",
        ),
        (
            r#"<w:r><w:t xml:space="preserve">Call </w:t></w:r><w:smartTag w:uri="urn:s" w:element="place"><w:smartTagPr><w:attr w:name="a" w:val="b"/></w:smartTagPr><w:r><w:t>London</w:t></w:r></w:smartTag>"#,
            "Call London",
        ),
        (
            r#"<w:customXml w:element="party"><w:customXmlPr><w:attr w:name="a" w:val="b"/></w:customXmlPr><w:r><w:t>ACME</w:t></w:r></w:customXml><w:r><w:t xml:space="preserve"> pays</w:t></w:r>"#,
            "ACME pays",
        ),
    ];
    for (runs, fragment) in built {
        let mut document = open(&format!("<w:p>{runs}</w:p>"));
        let text = document.text();
        document
            .format_text(&parse("p1"), fragment, Format::new().strike(true))
            .unwrap_or_else(|error| panic!("{runs}: {error}"));
        assert_eq!(
            formatted(&saved_main(&document), "strike"),
            [fragment],
            "{runs}"
        );
        assert_eq!(document.text(), text, "{runs}");
    }
}

/// Each refusal has its code and names the block, except a refusal of the fragment or
/// the format themselves, and leaves the document byte for byte as it was opened.
#[test]
fn refused_formatting_says_why_and_leaves_the_document_as_it_was() {
    let word_like = [
        // The field's code lies between the ends.
        ("p3", "page 4 for", "cuts_field"),
        // Into and out of a simple field.
        ("p4", ": 1 760", "cuts_field"),
        ("p4", "760 in", "cuts_field"),
        ("p6", "Buyer: ACME", "cuts_content_control"),
        ("p6", "Ltd.", "cuts_content_control"),
        // A tracked deletion and the start of an insertion, then the end of the insertion.
        ("p7", "is 120", "cuts_tracked_change"),
        ("p7", "120 EUR", "cuts_tracked_change"),
        // A hidden run lies between the ends.
        ("p13", "Visible middle", "cuts_hidden_text"),
        // The run's formatting is a tracked change of its own.
        ("p13", "middle", "cuts_tracked_change"),
        ("p11", "aa", "fragment_ambiguous"),
        ("p2", "20 days", "fragment_not_found"),
        ("p99", "x", "no_such_block"),
        ("p2", "", "empty_fragment"),
        ("p2", "15\u{1}", "invalid_character"),
    ];
    let bytes = fixture::word_like();
    for (address, fragment, code) in word_like {
        let mut document = Document::open(bytes.as_slice()).expect("opens");
        let error = document
            .format_text(&parse(address), fragment, bold())
            .expect_err(fragment);
        assert_eq!(error.code(), code, "{address} {fragment:?}: {error}");
        let names_the_block = !matches!(code, "empty_fragment" | "invalid_character");
        assert_eq!(
            error.address(),
            names_the_block.then(|| parse(address)).as_ref(),
            "{address} {fragment:?}"
        );
        assert_unchanged(&document);
    }

    let mut document = Document::open(bytes.as_slice()).expect("opens");
    let error = document
        .format_text(&parse("p2"), "15 days", Format::new())
        .expect_err("nothing to set");
    assert_eq!(error, EditError::EmptyFormat);
    assert_eq!(error.code(), "empty_format");
    assert_eq!(error.address(), None);
    assert_unchanged(&document);
}

/// Content that is not text between the ends would take a format the caller did not see;
/// ruby and alternate content cannot be formatted as one with the text around them.
#[test]
fn content_that_cannot_take_the_format_with_the_text_refuses_it() {
    let cases = [
        (
            r#"<w:r><w:t xml:space="preserve">Price </w:t><w:sym w:font="Symbol" w:char="F0B1"/><w:t>5 units</w:t></w:r>"#,
            "Price 5",
            "cuts_inline_content",
        ),
        (
            r#"<w:r><w:t>Clause</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r><w:r><w:t xml:space="preserve"> applies</w:t></w:r>"#,
            "Clause applies",
            "cuts_inline_content",
        ),
        (
            r#"<w:r><w:t xml:space="preserve">Area </w:t></w:r><m:oMath xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><m:r><m:t>x</m:t></m:r></m:oMath><w:r><w:t xml:space="preserve"> grows</w:t></w:r>"#,
            "Area  grows",
            "cuts_inline_content",
        ),
        (
            r#"<w:r><w:t xml:space="preserve">a </w:t></w:r><w:del w:id="1" w:author="R"><w:r><w:delText>old</w:delText></w:r></w:del><w:r><w:t xml:space="preserve"> b</w:t></w:r>"#,
            "a  b",
            "cuts_tracked_change",
        ),
        (
            r#"<w:ruby><w:rubyPr/><w:rt><w:r><w:t>kana</w:t></w:r></w:rt><w:rubyBase><w:r><w:t>base</w:t></w:r></w:rubyBase></w:ruby>"#,
            "kanabase",
            "cuts_ruby",
        ),
        (
            r#"<w:ruby><w:rubyPr/><w:rt><w:r><w:t>kana</w:t></w:r></w:rt><w:rubyBase><w:r><w:t>base</w:t></w:r></w:rubyBase></w:ruby><w:r><w:t>!</w:t></w:r>"#,
            "base!",
            "cuts_ruby",
        ),
        (
            r#"<w:r><w:t xml:space="preserve">a </w:t></w:r><mc:AlternateContent><mc:Choice Requires="x"><w:r><w:t>new</w:t></w:r></mc:Choice><mc:Fallback><w:r><w:t>old</w:t></w:r></mc:Fallback></mc:AlternateContent>"#,
            "new",
            "cuts_alternate_content",
        ),
        // An element docxee does not know is refused whichever end of the fragment it
        // holds.
        (
            r#"<x:wrap><w:r><w:t>ab</w:t></w:r></x:wrap><w:r><w:t>cd</w:t></w:r>"#,
            "bc",
            "cuts_inline_content",
        ),
        (
            r#"<w:r><w:t>ab</w:t></w:r><x:wrap><w:r><w:t>cd</w:t></w:r></x:wrap>"#,
            "bc",
            "cuts_inline_content",
        ),
        // A `w:t` split in two is written anew, which would drop what it holds besides
        // its text.
        (
            r#"<w:r><w:t>ab<!-- note -->cd</w:t></w:r>"#,
            "b",
            "cuts_inline_content",
        ),
        (
            r#"<w:r><w:t>ab</w:t></w:r><w:r><w:t>c<x:y k="1"/>d</w:t></w:r>"#,
            "bc",
            "cuts_inline_content",
        ),
    ];
    for (runs, fragment, code) in cases {
        let mut document = open(&format!("<w:p>{runs}</w:p>"));
        let error = document
            .format_text(&parse("p1"), fragment, bold())
            .expect_err(runs);
        assert_eq!(error.code(), code, "{runs}: {error}");
        assert_eq!(error.address(), Some(&parse("p1")), "{runs}");
        assert_unchanged(&document);
    }
}

/// A `w:t` that holds more than text moves whole when the fragment covers it, so formatting
/// keeps what it holds.
#[test]
fn a_text_element_covered_whole_keeps_what_it_holds_besides_text() {
    let mut document = open(r#"<w:p><w:r><w:t>ab<!-- note -->cd</w:t><w:t>ef</w:t></w:r></w:p>"#);
    document
        .format_text(&parse("p1"), "abcde", bold())
        .expect("formats");
    assert_eq!(
        body(&saved_main(&document)),
        "<w:p><w:r><w:rPr><w:b/><w:bCs/></w:rPr><w:t>ab<!-- note -->cd</w:t><w:t>e</w:t></w:r>\
         <w:r><w:t>f</w:t></w:r></w:p>"
    );
}

/// Run properties after a run's text are ignored, as Word ignores them. Splitting the run
/// in front of them would make them the new run's first child and hide its text, so the
/// edit is refused; formatting the text after them leaves them out of place.
#[test]
fn misplaced_run_properties_never_come_into_place() {
    let body = r#"<w:p><w:r><w:t>a</w:t><w:rPr><w:vanish/></w:rPr><w:t>b</w:t></w:r></w:p>"#;
    let mut document = open(body);
    assert_eq!(document.text(), "ab");
    let error = document
        .format_text(&parse("p1"), "a", bold())
        .expect_err("refused");
    assert_eq!(error.code(), "malformed_block", "{error}");
    assert_unchanged(&document);

    document
        .format_text(&parse("p1"), "b", bold())
        .expect("formats");
    let reopened = Document::open(document.save().expect("saves")).expect("reopens");
    assert_eq!(reopened.text(), "ab");
    assert!(!reopened.has_hidden_text());
}

/// An edit of a batch sees the text the edits before it wrote.
#[test]
fn a_batch_formats_text_that_an_earlier_edit_wrote() {
    let mut document = Document::open(fixture::word_like()).expect("opens");
    let base = document.revision();
    let next = document
        .apply(
            base,
            &[
                Edit::replace_text(parse("p2"), "15 days", "30 days"),
                Edit::format_text(parse("p2"), "30 days", bold()),
            ],
        )
        .expect("applies");
    assert_eq!(next.number(), base.number() + 1);
    let xml = saved_main(&document);
    assert_eq!(formatted(&xml, "bCs"), ["30 days"]);
}

/// A refused format undoes the replacement before it in the same batch.
#[test]
fn a_refused_format_undoes_the_whole_batch() {
    let bytes = fixture::word_like();
    let mut document = Document::open(bytes.as_slice()).expect("opens");
    let base = document.revision();
    let error = document
        .apply(
            base,
            &[
                Edit::replace_text(parse("p2"), "15 days", "30 days"),
                Edit::format_text(parse("p6"), "Buyer: ACME", bold()),
            ],
        )
        .expect_err("refused");
    assert!(
        matches!(error, BatchError::Refused { index: 1, .. }),
        "{error:?}"
    );
    assert_eq!(error.code(), "cuts_content_control");
    assert_eq!(document.revision(), base);
    assert_eq!(
        compare::raw_entries(&document.save().expect("saves")),
        compare::raw_entries(&bytes)
    );
    assert_unchanged(&document);
}

/// A refused edit leaves nothing: no edit is recorded and the document saves as the
/// package it was opened from.
fn assert_unchanged(document: &Document) {
    assert!(!document.is_edited());
    assert_eq!(
        document.save().expect("saves"),
        document.package().save().expect("saves")
    );
}
