# A7 · Handoff references that work elsewhere

[简体中文](A7-portable-references.zh-CN.md)

| | |
|---|---|
| Status | **built** |
| Release | 0.1 |
| Tracked by | [#269](https://github.com/Danceiny/harness/issues/269) |
| Read against | `0491cb0`, 2026-12-24 |

**A handoff with a home path, the workspace's own absolute path or a dead relative link cannot close a task.** The
gate holds for these. It is narrower than "no absolute paths": a path under a root it does not list, such as `/data`
or `/etc`, passes, and so does a link that leaves the workspace through `../`. Closing those holes is a small change
to one function.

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
| A path under a user's home, a temporary directory, `/opt`, `/mnt` or `/Volumes`; a drive letter; a file URL | Refused, with the line number |
| The workspace root or the user's home, wherever they are | Refused |
| A Markdown link to a file that is not in the workspace | Refused |
| Anything inside a code fence | Skipped: pasted output is evidence, not a reference |
| Web addresses, mail links, anchors in the page | Skipped |
| `/data/shared/x.txt`, `/etc/hosts`, `/srv/x`, as text or as a link target | Passes |
| A link to `../outside.md` that exists on this machine | Passes |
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
| Skip code fences | Check them too | Compiler output is full of local paths. Refusing it would push evidence out of the handoff |

### Failure modes

- **A reference hidden in a code fence.** It is not seen. The next reader finds it broken.
- **A route that looks like a file**, such as `/data/orders` in an HTTP interface: a longer list causes false alarms.
  Inside a code fence it is not checked.
- **A link that is right in another branch.** It is checked against the files here and now.
- **Several repositories under one root.** Links are resolved from the task's root, not from each repository.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Check and its patterns | [handoff.rs](../../rust/src/handoff.rs) | `check`, `absolute_pattern`, `link_pattern`, `blank_block` |
| Acceptance item | [tasks.rs](../../rust/src/tasks.rs) | `handoff::check` |
| Command | [work.rs](../../rust/src/commands/work.rs) | `cmd_handoff` |
| Local root rewritten at import | [bundle.rs](../../rust/src/bundle.rs) | `repoint`, `refresh_in` |

### What is left

The first three points of the target ([#269](https://github.com/Danceiny/harness/issues/269)). Done when the cases below pass and the present tests are unchanged.
The comment in `check` that absolute link targets "were reported above" is wrong for unlisted roots; the fix makes it
true.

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
| The link target `/data/shared/x.txt` | Refused; today it passes |
| A link to `../outside.md`, which exists here | Refused; today it passes |
| The text "GET /api/orders returns 200" | Passes |
| Compiler output with local paths in a code fence | Passes; built |

### What was run

On 2026-12-24, at `0491cb0` on Linux: the 25 tests selected by `handoff::` passed, among them
`check_reports_every_kind_of_machine_specific_path` and `check_ignores_paths_inside_code_fences`. With the real binary
in a scratch repository, each row of the table under "How it works today" was tried except the workspace root outside a
listed directory, the file URL, mail links and anchors, `/opt`, `/mnt` and `/Volumes`. The holes
listed there are observations. A handoff imported into a clone at
another path also passed the check.

### What this cannot show

No collection of real handoffs has been scanned, so nobody knows how often the holes matter. A reference that resolves
may still point to the wrong file.

## Open questions

- Should evidence ids in the handoff be resolved as well? Proposed: at export only, together with the change in
  [A6](A6-workspace-sync.md).
