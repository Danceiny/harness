# Optional local plan adapter

[简体中文](README.zh-CN.md)

This Python 3.9+ example uses the [Chat Completions response format](https://developers.openai.com/api/reference/resources/chat). It needs two different local models with explicit IDs, JSON-object output, and a trustworthy server that reports the real model and a unique completion ID. Each request is a separate session with no tools or prior conversation. The server must run locally without forwarding requests, aliasing both IDs to one model, or retaining sensitive prompts. The adapter cannot audit the server or protect records from their owner.

## Install privately

From this directory on a Unix host with `env -S`, choose a new directory outside any checkout. Replace the example IDs and integer ports with those of your local providers. Requests go only to `127.0.0.1` on the selected port at `/v1/chat/completions`. No proxies, redirects, API credentials or provider fallback.

```sh
umask 077
dir="$HOME/.local/plan-adapter"
mkdir -p -m 700 "$dir"
install -m 700 adapter.py "$dir/adapter"
printf '%s\n' '{"writer-v1":8001,"judge-v1":8002}' > "$dir/servers.json"
```

Use the [plan configuration](../../docs/planning.md) with the **expanded absolute path** to this installed executable. Keep the directory private (0700) and the server file owner-only (0600).

## Draft and review

Set `task` to the full task ID. Prepare sanitized text in `brief.txt` (up to 64 KiB). Check permission to use the models first. Run these steps from the task checkout, stopping on errors.

```sh
draft="$dir/$(printf %s "$task" | shasum -a 256 | cut -d' ' -f1).md"
"$dir/adapter" draft "$task" writer-v1 < brief.txt
harness prove --task "$task" -- "$dir/adapter" author "$task" writer-v1
```

Set `author` to the resulting evidence ID. For a revision, replace `new` with the version you read and add the matching `--requirements` value.

```sh
harness plan save --task "$task" --base new --stdin --author-evidence "$author" < "$draft"
harness plan show --task "$task" --json
```

For a decision boundary, add [blind reading cases](../../docs/planning.md#test-what-a-reader-actually-understood) to the save. The adapter sends the questions without their answer key in the first request. The binary scores the ordered decisions and quotations independently of the second vote.

Set `rev` to the saved revision. Check the task goal, criteria and decision notes for sensitive content before sending them to the judge.

```sh
harness plan review --task "$task" --rev "$rev"
harness plan check --task "$task" --json
```

The latest successful draft response per task stays beside the adapter in a private file named by the task ID's SHA-256. The author command derives both session and run from the provider completion ID and hashes the exact Markdown bytes. Re-draft after changes. Remove temporary copies and retire stored origins per local retention rules.

A missing server, mismatched model or malformed answer yields no approval. A connection failure or timeout returns 75 for the review retry policy. Run `python3 -B -m unittest -q test_adapter.py` in this example directory for offline protocol checks with stub responses. They do not measure any real model.
