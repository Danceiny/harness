# A7 · Handoff references that work elsewhere

[简体中文](A7-portable-references.zh-CN.md)

| | |
|---|---|
| Status | **built** |
| Release | 0.1; gaps closed after 0.2.9 |
| Tracked by | [#269](https://github.com/Danceiny/harness/issues/269) |
| Read against | `44e4074` with the change for #269, 2026-12-25 |

**A handoff with a home path, the workspace's own absolute path, any absolute link target or a link that leads
outside the workspace cannot close a task.** The gate holds for these. A link target that starts with `/` is refused
whatever the root is, and a relative target is resolved against the task's root, following symlinks, before it is
checked; a path in plain text under a root outside the list, such as `/data`, is still caught only when the list names
it.

## Requirement and scope

Whoever opens the handoff on another machine can follow every reference in it. So files are named from the
workspace root, and links lead to something that is there.

Out of scope: whether the note is up to date (A5), and whether a web address answers.

## Design

### How it works today

`check` reads the handoff line by line. The block that harness writes itself is skipped: it names the local workspace
on purpose, and an import rewrites it.

| Written in the handoff | Result today |
|---|---|
| A path under a user's home, a temporary directory, `/opt`, `/mnt`, `/Volumes`, `/data`, `/srv`, `/etc`, `/usr` or `/workspace`; a network share; a drive letter; a file URL | Refused, with the line number |
| The workspace root or the user's home, wherever they are | Refused |
| A Markdown link target starting with `/`, or a home path, drive letter, file URL or network share as a target | Refused, with the line number |
| A link that resolves outside the workspace, through `../` or a symlink, whether or not the file exists here | Refused, with the line number |
| A Markdown link to a file outside the workspace | Refused |
| Anything inside a code fence | Skipped: pasted output is evidence, not a reference |
| Web addresses, mail links, anchors in the page | Skipped |
| `/api/orders` or `/v1/users` in plain text | Passes: a route, not a file |
| A file name in backticks that does not exist | Passes |

The same function backs `harness handoff --check` and the `handoff` item of the Definition of Done. That item is why
an agent cannot talk its way past.

### Target

1. A Markdown link target that starts with `/` is refused, whatever the root is.
2. Plain text gets a longer list of roots: `/data`, `/srv`, `/etc`, `/usr`, `/workspace` and network shares. It stays
   a list, since `/api/orders` is a route, not a file.
3. A link that resolves outside the workspace is refused, even if the file exists here.
4. A missing file in backticks stays a pass. A handoff may name a file that is still to be written.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| Refuse and name the line | Rewrite the path | Harness cannot know what the author meant, and text below the block belongs to the author |
| List roots for plain text, any root for links | Refuse every word that starts with `/` | URL routes are common in handoffs. A link target is always a reference |
| Resolve a link from the task root, symlinks followed | Check only the text of the target | `docs/../..` and a symlink read as harmless text but open a file outside on some other machine |
| Skip code fences | Check them too | Compiler output is full of local paths. Refusing it would push evidence out of the handoff |

### Failure modes

- **A reference hidden in a code fence.** It is not seen. The next reader finds it broken.
- **A route that looks like a file**, such as `/data/orders` in an HTTP interface: a longer list causes false alarms.
  Inside a code fence it is not checked.
- **A link that is right in another branch.** It is checked against the files here and now.
- **Several repositories under one root.** Links are resolved from the task's root, not from each repository.
- **A link that leaves the workspace and comes back**, such as `docs/../../repo/docs/a.md`: resolved as a whole, it
  stays inside the workspace and passes.
- **A target that does not exist yet under a path that does not exist either.** It is normalized lexically from the
  deepest existing ancestor, so a `..` beyond the root is still refused.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Check and its patterns | [handoff.rs](../../rust/src/handoff.rs) | `check`, `absolute_pattern`, `absolute_link_target`, `link_pattern`, `resolved_target`, `blank_block` |
| Acceptance item | [tasks.rs](../../rust/src/tasks.rs) | `handoff::check` |
| Command | [work.rs](../../rust/src/commands/work.rs) | `cmd_handoff` |
| Local root rewritten at import | [bundle.rs](../../rust/src/bundle.rs) | `repoint`, `refresh_in` |

### What is left

Nothing of the target. All three gaps this page tracked are closed (#269). What would reopen it: a real handoff
whose plain-text path under an unlisted root passes when it mattered.

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed) |
|---|---|---|
| Missed references | Machine-bound references that pass, over those planted in a fixture set | 0 for links; 5% or less for plain text |
| False alarms | Refused lines whose reference works elsewhere, over refused lines | 5% or less |
| Broken after a move | References that fail in a second clone at another path, over all references | 0 |

### Cases

| Case | Expected |
|---|---|
| A link to an existing file in the workspace | Passes; built |
| A link to a missing file | Refused with its line; built |
| A path in someone's home, or with a drive letter | Refused; built |
| The link target `/data/shared/x.txt`, `/etc/hosts`, `/srv/x`, `/workspace/x` or `//server/share/x` | Refused; built |
| A link to `../outside.md`, which exists here | Refused; built |
| A link through a symlink to a file outside the workspace | Refused; built |
| The text "GET /api/orders returns 200" | Passes; built |
| Compiler output with local paths in a code fence | Passes; built |

### What was run

On 2026-12-25, on macOS (aarch64), at `44e4074` with this change: `cargo test --locked --offline -p harness --lib
handoff::` passed, 31 tests. The 26 handoff tests present before this change all pass unchanged, including
`check_reports_every_kind_of_machine_specific_path` and `check_ignores_paths_inside_code_fences`. The new tests are
`check_refuses_every_absolute_link_target`, `check_reports_the_extended_roots_in_prose`,
`check_refuses_a_link_that_resolves_outside_the_workspace`,
`check_accepts_links_inside_the_workspace_and_routes_in_prose` and
`check_refuses_a_link_through_a_symlink_that_leaves_the_workspace`. `cargo test --locked --offline -p harness --test
docs` passed, 27 tests.

### What this cannot show

No collection of real handoffs has been scanned, so nobody knows how often the holes matter. A reference that resolves
may still point to the wrong file. A route in plain text whose first segment is one of the listed roots, such as
`/data/orders`, is refused.

## Open questions

- Should evidence ids in the handoff be resolved as well? Proposed: at export only, together with the change in
  [A6](A6-workspace-sync.md).
