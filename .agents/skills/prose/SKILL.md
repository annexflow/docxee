---
name: prose
description: Always use this skill before writing or editing markdown documentation in the docxee repository
---

# Documentation

## Where documents live

- `README.md` — what the crate is, how it differs, what it does not do, and the plan. It is
  the crates.io page: keep it accurate for users, not contributors.
- `AGENTS.md` — the map of the repository and the rules for changing it.
- `docs/adr/` — why a decision was taken and what was rejected. A new decision gets the next
  number; a replaced one gets its status updated with a link to the new record.
- `tests/fixtures/README.md` — what each fixture holds and how it was made.

## Style

- English everywhere: the repository is public.
- Start a document with a short statement of its purpose.
- Describe the current state; history belongs in ADRs and git.
- Measurements carry their date and conditions; an estimate is never presented as a
  measurement.
- Do not duplicate a table or a list that lives elsewhere: link to it.
- Keep code identifiers as in the code, in backticks.
