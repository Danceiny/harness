# Private surface counts

The operations view counts explicit UI actions separately from their underlying commands.
Record one attempt and exactly one success or failure for each observed action. For a given
action, use successes divided by attempts. Never add these to CLI attempts or interpret
them as people, delivered projects or completed business goals.

| Feature prefix | Action | Scope and terminal result |
|---|---|---|
| `ui_desktop_`, `ui_orca_` | section, select, checks, notes | Navigation control, row or inspector tab activated. Acknowledges the local UI transition only. |
| Same | decide, setup_approvals, accept, continue_task, orca_send | Completion of the selected operation. Rejection, a thrown error or a negative receipt counts as failure. |
| Same | govern, team | Explicit governance changes including batch controls and confirmed team writes. Busy responses count as failures. Automatic overview and snapshot reads are excluded. |
| `ui_plugin_` | open, refresh, draft | Claude Code panel placed, manual refresh ready, draft filled. Occupied prompt counts as a failed draft. Drafting does not grant approval. |
| Same | resume, handoff, evidence, checkpoint | Configured local Codex/ChatGPT MCP tool returned success or error in a selected project. Unconfigured clients and unrecognized tool names are excluded. |

Shared renderer code skips demo and phone views. Passive reads and rerenders do not
emit UI receipts. The CLI evaluates the policy in the verified task folder on project
actions or outside repositories for global controls. A path is used only to establish
the local working directory. An organization scoped to repositories does not receive
global controls. Claude Code uses its adopted checkout. MCP uses its selected checkout.
The CLI permits only predefined action/result pairs. Old voluntary grants require
renewal before sending UI counts. A missing CLI, an older bridge, lost local writes
and policy restrictions can all result in missing samples.

## Verification

- Run `node --test tests/telemetry-surfaces.mjs` after building the CLI. Set
  `HARNESS_TEST_BINARY` to check an alternate package. Covers workbench controls,
  the Orca adapter, real MCP entrypoint, rejection, disclosure and local policy.
- Run `sh orca/test.sh` for the staged distribution and isolated worker/CLI path.
- The desktop crate tests its process boundary. Claude Code tests run on a copy
  containing only the plugin files as described in [integrations](../docs/integrations.md).
