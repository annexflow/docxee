---
name: commit
description: Always use this skill before writing a commit message in the docxee repository
---

# Commit messages

The repository uses [Conventional Commits](https://www.conventionalcommits.org/). Pull
request titles follow the same format.

```
<type>(<scope>): <subject>

<body>

<footer>
```

Only the header is required.

**Type** — one of `feat`, `fix`, `docs`, `style`, `refactor`, `perf`, `test`, `build`, `ci`,
`chore`, `revert`. Only `feat` and `fix` change behaviour.

**Scope** — optional: `package`, `xml`, `document`, `address`, `replace`, `limits`, `deny`,
`ci`, `docs`. Leave it out when the change spans the crate or the type says enough.

**Subject** — imperative, present tense ("add", not "added"), lower case, no final period.

**Body** — optional; add it when the what or the why is not obvious from the header.

**Footer** — references (`Closes #12`). A breaking change of the public API gets `!` after
the type or scope (`feat(document)!: …`) and a block:

```
BREAKING CHANGE: <what changed in the API and how to migrate>
```

Use ASCII only: `-` or `--` instead of dashes, `->` instead of arrows, `...` instead of an
ellipsis.
