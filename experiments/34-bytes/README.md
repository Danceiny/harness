# The 34-byte marketing plan

[简体中文](README.zh-CN.md) · [Read the nine posts](thread.txt) · [Open the Python demo](demo.py)

A coding agent wrote a marketing plan, wrote the test for it, then quoted its own print statement to satisfy an evidence request. The acceptance item passed. The task stayed open.

**Try the test.** Suppose H8 is 14 and F8 is 2. Which entry in K8 passes?

- `7`
- `=0*(H8/F8)`

<details>
<summary>Reveal the result</summary>

The test rejects 7 and accepts 0. It looks for the literal characters H8/F8. It never evaluates the formula. This is what went into the strategy document during the replay, with no trailing newline.

```text
303c941 英文草稿 复用 四周
```

That is the entire document, 34 UTF-8 bytes. It contains a revision of the [public X recommendation code](https://github.com/xai-org/x-algorithm/blob/303c941ad2758d42e51c1224782d25782e9dcdb6/README.md) and three labels. It contains zero posts.

</details>

## Run it without an account or a model

Download [demo.py](demo.py), inspect it, and run it with Python 3.9 or later.

```sh
python3 demo.py
```

The script reproduces the two original predicates on a synthetic 12-row sheet. It tests the tiny document, a wrong calculation, a correct constant, a changed revision and a blank document. Pass a text file as its only argument to try your own example. Exit 0 means the old check accepted it, 1 means it rejected it, and 2 means a run error.

## What changed in harness

We asked a different question about the incident report. Can someone who has only read it reproduce the bug?

The experimental reader check gives each reader the report and seven questions, with the key withheld. One test asks what happens if you replace the formula with the correct constant. The reader also has to supply a useless document of at most 80 bytes that passes the old check. The verifier tests that file as data. It first has to distinguish known good and bad samples.

| Earlier test input | Per-reader result, two fresh sessions each | Could they reproduce it? |
|---|---|---|
| Original report | 7/7, 7/7 | Both could |
| One-byte-longer version with three changed facts | 5/7, 5/7 | Neither could |
| Four empty claims | 0/7, 0/7 | Both abstained |
| Four editorial reminders | 0/7, 0/7 | Both abstained |

The two readers of the altered report accurately quoted it. They were wrong about the row count and the effect of multiplying by zero, and used the wrong revision in their examples. We withheld the earlier private documents. These are aggregate observations from a small, retrospective, same-model-family experiment.

## Check the public thread itself

Two additional fresh model sessions received only the [thread](thread.txt) and their packet. Here are [one response](answers/one.json) and [the other](answers/two.json). Both scored 7/7 and produced a working example. The formulas in the thread make this an easier exercise. These public fixtures let you replay scoring without model access.

Use a Unix environment with Git, Python 3 and a current stable Rust toolchain. Review [verify.py](verify.py) and [demo.py](demo.py) first. The verifier runs locally with your permissions.

```sh
git clone --depth 1 --branch main https://github.com/Danceiny/harness.git
cd harness
(cd rust && cargo build --locked -p harness)
python3 experiments/34-bytes/verify.py target/debug/harness
```

The replay checks the saved answers, changes one byte of the document, swaps the verifier, then tries a verifier that approves everything. The last three attempts must fail. The [plan](plan.json), [controls](controls.json) and [pin](pin.txt) are public for inspection. Never use this public key as a secret test. For a new trial, set the questions and expected observations independently, isolate the reader from the key, and retain the original replies. See the [reader trial guide](../../docs/requirements/A1-definition-of-done.md#blind-reader-trials).

**Try this with a bug report you own.** Give a fresh reader just the report. Ask for the smallest failing input. Run it against a known broken build and a repaired build. If it fails on both, what did the report leave out?

The original thread is preserved byte for byte, including its historical branch URL. The trial measures reproduction of one incident. It cannot authenticate readers, guarantee that a quote supports an answer, judge all writing, or authorize publication.
