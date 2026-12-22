#!/usr/bin/env python3
"""Replace machine-specific paths in RSI-008 result files with placeholders.

The docs test rejects a home-directory path in any shipped file, so the recorded
briefs and probe answers keep `<SCRATCH>` where the scratch world stood and
`<REPO>` where the checkout stood. Text is unchanged otherwise.

Usage: python3 sanitize.py FILE [FILE ...]   (in place)
"""

import os
import re
import sys


def sanitize(text):
    text = re.sub(r"/var/folders/[^\s\"\\]+/T/rsi-008-[^\s\"\\]*", "<SCRATCH>", text)
    text = re.sub(r"/tmp/rsi-008-[^\s\"\\]*", "<SCRATCH>", text)
    text = re.sub(r"/private/tmp/rsi-008-[^\s\"\\]*", "<SCRATCH>", text)
    text = re.sub(r"/Users/[A-Za-z0-9._-]+/[^\s\"\\]*/issue24", "<REPO>", text)
    text = re.sub(r"/Users/[A-Za-z0-9._-]+/[^\s\"\\]*", "<HOME>", text)
    return text


def main():
    for path in sys.argv[1:]:
        with open(path, encoding="utf-8") as fh:
            text = fh.read()
        fixed = sanitize(text)
        if fixed != text:
            with open(path, "w", encoding="utf-8") as fh:
                fh.write(fixed)
            print("sanitized", path)
        else:
            print("clean", path)


if __name__ == "__main__":
    main()
