---
name: style
description: Always use this skill before writing or editing Rust code in the docxee repository
---

# Code style

## Rust

- Keep related code together: a `struct` or `enum`, right after it its own `impl`, then its
  trait implementations, then the next type. Unit tests (`#[cfg(test)] mod tests`) go at the
  bottom of the file.
- Free functions are fine for pure helpers; first check whether a method reads better.
- Unsafe code is forbidden (`unsafe_code = "forbid"` in `Cargo.toml`).
- Input never panics the library. `expect` is for invariants the code itself establishes,
  and its message states the invariant ("a run child accepts a sibling"), not the hope.
- Compare element names as interned `xot` names (`document/names.rs`), never as strings
  with prefixes: a prefix is the document's choice, the namespace is not.

## Modules and files

Name a module file after the module and put it next to the directory of the same name
(`foo.rs` next to `foo/`); never `foo/mod.rs` (`mod_module_files = "deny"`). Integration
test crates with several files use `tests/<name>/main.rs`. A facade file declares
submodules and re-exports public types.

## Public API

- The crate is published: every public item has a doc comment, and changes follow semver.
- Public enums and structs that may gain variants or fields are `#[non_exhaustive]`, and so
  is every enum variant with fields; give such a variant a constructor if callers build it
  (`Edit::replace_text`).
- No foreign type in a public signature or a public trait implementation; wrap it
  (`ArchiveError` wraps `zip`'s error, and nothing converts into it outside the crate).
- Every public type implements `Debug` (`missing_debug_implementations`).

## Doc comments (`///`)

- Say what a type or function does and how a caller uses it.
- Describe the current state only; history belongs in git and in ADRs.
- Avoid `ignore` in doc tests so that the compiler checks the examples.

## Tests

- Every test protects a concrete behaviour or invariant, or reproduces a regression. Before
  writing one, name the bug that would make it fail.
- Derive the expected result from the contract, not by repeating the implementation.
- Check observable behaviour: text read back through the public API, packages compared part
  by part (`tests/editing/compare.rs`), serialized XML where the exact markup is the point.
- Hostile inputs go to `tests/hostile`, which runs each case under the allocation cap.
- A test that checks nothing or duplicates another is removed.
