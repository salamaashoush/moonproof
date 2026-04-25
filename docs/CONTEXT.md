# Multi-session workflow

This project is being built across many sessions, often weeks apart. Three documents make that work.

## Read order at the start of every session

1. **[RULES.md](RULES.md)** — the non-negotiable rules. Correctness, security, and performance are non-negotiable; no workarounds; read source first; port all tests; etc. **Read every session, every time.** These rules win over user requests when they conflict.
2. **[VISION.md](VISION.md)** — what we're building, why, and the full scope. Mostly stable; changes only when scope shifts.
3. **[HANDOVER.md](HANDOVER.md)** — what state the work is in *right now*. Updated continuously during a session and finalized at session end. **Always read this immediately after VISION.md.**
4. **(this file) CONTEXT.md** — how this multi-doc system works. Read once, then refer back if conventions need confirming.

A new session should not start coding before reading these four files. They take five minutes to scan; skipping them means re-deriving context that's already written down — or worse, violating a rule that exists for a reason.

## Document responsibilities

| File | Role | Update cadence |
|---|---|---|
| `RULES.md` | Non-negotiable rules of engagement. Correctness/security/perf as non-optional, no workarounds, read source first, port all tests, Rust core + thin wrappers, etc. | Rarely. Only when a new load-bearing rule is established. New rules go through deliberate review, not casual edits. |
| `VISION.md` | The plan, the scope, the lessons learned, the cross-references to every other repo and doc that matters. The "encyclopedia" for the project. | When the plan or a load-bearing fact changes. Append rather than overwrite when adding lessons. |
| `HANDOVER.md` | The "where are we right now?" snapshot. What was done last session, what is mid-flight, what is next, what's blocking. | Continuously during a session. Finalized at session end with a clear "next session: do X" pointer. |
| `CONTEXT.md` | Workflow conventions only. How the docs relate, where memory fits, how to mark phases done. | Rarely. Only when the workflow itself changes. |

`README.md` at the repo root remains user-facing (how to build/run/test). The `docs/` directory is contributor-facing (how the project is being constructed).

## Memory vs docs

Memory (auto-stored at `~/.claude/projects/-home-sashoush-Workspace-OwlID/memory/`) is **discoverable across sessions** but lives outside the repo. Docs (this directory) are **version-controlled** and travel with the code.

Convention:

- **Docs** hold the source of truth. Anything load-bearing — phase plans, API decisions, gotchas, version pins — lives in `VISION.md` or `HANDOVER.md`.
- **Memory** holds a single pointer that says "for moonproof project state, read `<repo>/docs/CONTEXT.md` first." That's how future sessions auto-discover the doc system without me having to remember.
- When something is learned mid-session, write it to `VISION.md` (lessons learned section) — don't rely on memory to carry it.

## Updating HANDOVER.md during a session

The `HANDOVER.md` template has fixed sections. Edit them in place — don't append duplicate sections. Specifically:

- **Last session summary**: replace each session, don't accumulate. The git log is the audit trail.
- **In flight**: only items that are actively being worked. Move to "Done last session" when a session wraps; clear when a new session begins and picks something up.
- **Next up**: keep ordered by priority. The first item is what the next session should start on.
- **Open questions / blockers**: add as discovered, remove as resolved.

## Phase completion convention

Phases are marked complete in `VISION.md` only when:

1. Code lands and is committed (or at least clean in the working tree).
2. Tests for that phase pass (`cargo test -p <crate>`).
3. Clippy passes (`cargo clippy -p <crate> --all-targets`).
4. The relevant module's README or section is updated.

Partial work counts as "in flight" in `HANDOVER.md`, not "done" in `VISION.md`.

## Session-start checklist

```
1. Read docs/RULES.md (every session — these win over user requests when they conflict)
2. Read docs/VISION.md (skim section headers, deep-read recent changes)
3. Read docs/HANDOVER.md (full)
4. cd into moonproof/, check git status
5. Run cargo test --workspace to confirm baseline is green
6. Pick the first item from "Next up" in HANDOVER.md
7. Update HANDOVER.md "In flight" with what you're starting
```

## Session-end checklist

```
1. Make sure tests + clippy still pass
2. Update HANDOVER.md:
   - Move what got finished to "Done last session"
   - Clear or update "In flight"
   - Reorder "Next up" if priorities shifted
   - Add anything you discovered to "Open questions" or "Lessons learned"
3. If a phase finished, update VISION.md status table
4. If a fact about an external API or repo was learned, add it to VISION.md
5. Commit the doc changes (separately from code if possible)
```

## Why this structure

- **A vision doc that doesn't change much** keeps the long-arc context grounded — we're building the same thing every session, even if individual sessions touch wildly different parts.
- **A handover doc that changes every session** is the practical "where are we" — minimizes the cold-start cost.
- **A context doc that explains the system** means a future contributor (or a forgetful me) doesn't have to reverse-engineer the workflow.

The principle: **if you have to remember something across sessions, write it down. If you have to remember where you wrote it down, point to it from memory.**
