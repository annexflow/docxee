---
name: check
description: Always use this skill to verify a change locally before committing or opening a pull request in the docxee repository
---

# Verifying a change

Run the same checks as CI before finishing any task:

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
RUSTDOCFLAGS="-Dwarnings" cargo doc --no-deps --locked
cargo deny --locked check
```

- **Tools** — the versions CI uses: `cargo install --locked cargo-deny@0.20.2`.
- **Minimum supported Rust** — when a change touches dependencies or uses a recent language
  feature, also build with the `rust-version` of `Cargo.toml`, as the `msrv` job does:

  ```sh
  msrv="$(sed -n 's/^rust-version = "\(.*\)"$/\1/p' Cargo.toml)"
  rustup toolchain install "$msrv" --profile minimal
  cargo "+$msrv" check --locked --all-targets
  ```

- **The package** — when a change adds a file that tests or examples read, or touches
  `include` in `Cargo.toml`, run the tests from the package as the `package` job does:
  `cargo package --locked`, unpack `target/package/docxee-*.crate` into a scratch
  directory and run `cargo test --locked` there.
- **External corpus** — when a change touches parsing, serialization or saving, run the
  round-trip tests over more documents than the fixtures. `DOCXEE_CORPUS` names a directory
  of `.docx` files that stay outside the repository:
  `DOCXEE_CORPUS=~/docx-corpus cargo test --test editing roundtrip`.
- **Time and memory** — when a change touches opening, indexing, editing or saving, compare
  `cargo run --release --example measure` with the table in `docs/performance.md`, and
  update the table when the numbers move.
- **Another reader** — on macOS, an edited file can be read back by Cocoa's DOCX reader:
  `cargo run --example replace -- in.docx out.docx p1 "old" "new" && textutil -convert txt -stdout out.docx`.

In the final message, name the checks that actually ran and any limitation (for example,
that no check opened the result in Word).
