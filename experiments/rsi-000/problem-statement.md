# Problem statement (given to the blind candidate agent)

Repository: harness (Rust CLI under `rust/`), checked out at cb50517 with no remote and no later commits.

When a session starts in a repository with a task in hand, harness prints a session brief (the text
`harness brief` prints, and that the `session-start` hook injects). At the default settings the tail of
the brief is cut off: the `Skills: ...` line, the `Method: ...` line, and the final sentence
`Done is `harness done`, never a sentence.` are missing.

The brief grew because the Level / Problem / Skills lines were added and the Method line got longer, so
the tail no longer fits the default character budget.

Fix it so that the brief keeps those tail lines at the default settings for a task in hand (a task with
a goal, a DoD, a layer and a next step in the handoff), and existing tests pass.
