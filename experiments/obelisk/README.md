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
