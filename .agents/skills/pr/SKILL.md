---
name: pr
description: Always use this skill before opening a pull request in the docxee repository
---

# Pull requests

Work reaches `main` only through pull requests, which the owner reviews.

## Describe the whole branch, not the last commit

Read the full diff against the base branch first:

```sh
git diff main...HEAD
git log main..HEAD
```

## Title

The Conventional Commits format of the [`commit`](../commit/SKILL.md) skill.

## Body

Short and to the point:

- **Summary** — what the change does and why, from the full diff. Call out changes to the
  public API and to the guarantees in `AGENTS.md` ("What must not break").
- **Testing** — the checks that ran (the [`check`](../check/SKILL.md) skill) and their
  limits, for example which corpus the round trips covered and that nothing opened the
  result in Word.
- **Disclaimer** — if an AI agent prepared the change, name the model and how it was used.
