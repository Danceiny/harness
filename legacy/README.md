# The Python harness

The harness as it was before the Rust port: the package (`src/harness/`), its launcher
(`bin/harness`), its tests, and `record.py`, which drove it over the golden corpus. Kept verbatim, the
way the tree stood when the Rust binary became the product.

**Nothing uses it.** It is not built, not tested, not installed; no gate, script or document of the
product reads it; and the Rust binary does not take it as a spec (`rust/PORTING.md`). It is here for
research: to be read next to the Rust, and run by hand when the two are compared on one machine — for
how long a hook takes, for what a command prints.

It needs Python 3.9 or later and nothing else. Like the binary, give it a home of its own:

```sh
HARNESS_HOME="$(mktemp -d)" python3 legacy/bin/harness --help
python3 -m unittest discover -s legacy/tests -t legacy
```

The text the product ships is in `rust/data/`; the copies under `src/harness/data/` are what this
Python reads, and they stay as they were.

Its tests are kept as they were. The ones that read the repository around the old location — the
documentation, the examples, the installer, the plugin's layout — look for files that are not here and
do not pass; the other 834 of the 944 do (Python 3.12). `record.py` assumes it sits in
`rust/tests/golden/` beside the corpus, with this Python at the root of the repository.
