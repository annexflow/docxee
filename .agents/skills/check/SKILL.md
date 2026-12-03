---
name: check
description: Always use this skill to verify a change locally before committing or opening a pull request in the docxee repository
---

# Verifying a change

Run the same checks as CI before finishing any task:

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo clippy --all-targets --all-features --locked -- -D warnings
cargo test --all-features --locked
RUSTDOCFLAGS="-Dwarnings" cargo doc --no-deps --all-features --locked
cargo deny --locked check
```

Clippy runs twice so that code behind the `markdown` feature and the build without it
both stay clean; the tests and docs cover every feature.

- **Tools** — the versions CI uses: `cargo install --locked cargo-deny@0.20.2`.
- **Minimum supported Rust** — when a change touches dependencies or uses a recent language
  feature, also build with the `rust-version` of `Cargo.toml`, as the `msrv` job does:

  ```sh
  msrv="$(sed -n 's/^rust-version = "\(.*\)"$/\1/p' Cargo.toml)"
  rustup toolchain install "$msrv" --profile minimal
  cargo "+$msrv" check --locked --all-targets --all-features
  ```

- **The package** — when a change adds a file that tests or examples read, or touches
  `include` in `Cargo.toml`, run the tests from the package as the `package` job does:
  `cargo package --locked`, unpack `target/package/docxee-*.crate` into a scratch
  directory and run `cargo test --all-features --locked` there.
- **Fuzz targets** — when a change touches `fuzz/`, or a public signature the targets
  call, format and build them as the `fmt` and `fuzz` jobs do:
  `cargo fmt --manifest-path fuzz/Cargo.toml -- --check` and
  `cargo +nightly fuzz build`. A change to parsing or editing earns a run of the targets
  it reaches ([fuzz/README.md](../../../fuzz/README.md)).
- **External corpus** — when a change touches parsing, serialization or saving, run the
  round-trip tests over more documents than the fixtures. `DOCXEE_CORPUS` names a directory
  of `.docx` files that stay outside the repository:
  `DOCXEE_CORPUS=~/docx-corpus cargo test --test editing roundtrip`.
- **Time and memory** — when a change touches opening, indexing, editing or saving, compare
  `cargo run --release --example measure` with the tables in `docs/performance.md`, and
  update them when the numbers move. A change to the Markdown writer adds
  `--features markdown`.
- **Another reader** — on macOS, an edited file can be read back by Cocoa's DOCX reader:
  `cargo run --example replace -- in.docx out.docx p1 "old" "new" && textutil -convert txt -stdout out.docx`.
  A document written from Markdown, the same way:
  `cargo run --features markdown --example markdown -- in.md out.docx && textutil -convert txt -stdout out.docx`.

In the final message, name the checks that actually ran and any limitation (for example,
that no check opened the result in Word).
