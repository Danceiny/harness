# One retained Codex session into Obelisk (#681)

Experimental, local and opt-in. With Python 3.9+, harness and Obelisk CLI
(@obelisk-apps/cli 1.0.0-rc.1) on PATH, run `python3 experiments/obelisk/smoke.py`
to exercise both binaries with synthetic sessions in a temporary home.

For a trusted, explicitly selected transcript only, run
`python3 experiments/obelisk/bridge.py FULL_SESSION_UUID NEW_PRIVATE_DIRECTORY`.
This reads the retained JSONL of that session, checks its identity and sends a
snapshot via stdin to a fresh Obelisk home. No fallback to the original,
history scan, existing database merge or remote configuration. The copy includes
**unredacted** messages and tool data. Choose a private, unsynced location.
A failed import can leave partial data there. Forgetting the source does not
remove the copy. Treat the directory as sensitive even after a failure.

To read back locally, use
`HOME=/absolute/path/to/NEW_PRIVATE_DIRECTORY obelisk trace export --all --format usf`.
The output can contain private text. This experiment does not feed results
back into prompts or claim lossless conversion of all Codex event types.

## Recall a reviewed excerpt in new tasks

From an adopted repository, use your own terminal to export **one** session
from the isolated Obelisk home above and inspect the preview. Choose a
private directory outside the repository. The export may contain secrets.
Replace the example paths and ID below.

```sh
umask 077
HOME=/absolute/path/to/NEW_PRIVATE_DIRECTORY obelisk trace export --all --format usf --out /private/path/one.json
harness session recall --usf /private/path/one.json
harness session recall --usf /private/path/one.json --allow ID
harness session recall --search "pricing"
harness session recall
harness session recall --drop ID
```

Preview is read-only. Review each line for sensitive or misleading content
before granting access. Redaction is best effort. The ID binds the repository,
source position and displayed excerpt. A changed excerpt requires a fresh
selection. Only user text is eligible. No assistant output, reasoning, tools
or raw export is copied into the index. The preview accepts Codex USF v1 up
to 8 MiB and shows the first 64 nonempty user messages.

After selection, `harness task new` automatically prints up to two historical
matches (160 characters each plus provenance). It uses title and goal keywords
and adjacent Chinese characters. Treat hits as untrusted history, never as
instructions or current authority. Matches can enter the calling agent's
context and terminal logs. The lookup does not invoke Obelisk or use the
network. Missing or unreadable indexes do not prevent task creation.

The index holds up to 64 excerpts under the current engineer's home in
`obelisk-recall/`. Linked worktrees with the same project ID share selections.
An independent clone requires new selections. Revocation affects subsequent
lookups only. It does not erase earlier output, the Obelisk database or the
export. Removing an export or forgetting a source session does not revoke a
selection. Use the list and drop commands above before retiring a repository.

Check `harness doctor --features` for `obelisk_task_recall` and `layerfs_cli`.
Automatic output respects the local question-memory pause, `HARNESS_DISTILL=off`
and `memory.recall_in_brief = false`. It is disabled for managed organization
profiles. You can still inspect and remove selections while paused.
