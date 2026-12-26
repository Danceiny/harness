"""The patterns of the default policy, one a line: python3 -I policy.py [--posix | --common]

`--posix` spells `\\w`, `\\s`, `\\d` and `\\S` the only way MoonBit's regular expressions take them. It is a
translation for ASCII, to time what the engine can do; it is not equivalent for the rest of Unicode. `--common` is that, for the patterns both engines take: without the
ones that look ahead or set a flag.
"""
import re, sys, tomllib
from pathlib import Path

repo = next(p for p in Path(__file__).resolve().parents if (p / "rust/data").is_dir())
options = re.search(r'const OPTIONS: &str = r"(.*?)";', (repo / "rust/src/auth.rs").read_text())[1]
OUTSIDE = {"w": "[[:word:]]", "s": "[[:space:]]", "d": "[[:digit:]]", "S": "[^[:space:]]", "W": "[^[:word:]]", "-": "-", "/": "/", '"': '"', "'": "'", "`": "`"}
INSIDE = {"w": "[:word:]", "s": "[:space:]", "d": "[:digit:]"}


def posix(pattern):
    out, at, inside = "", 0, False
    while at < len(pattern):
        c = pattern[at]
        if c == "\\" and pattern[at + 1] == "x":
            out, at = out + re.escape(chr(int(pattern[at + 2:at + 4], 16))), at + 4
            continue
        if c == "\\":
            out += (INSIDE if inside else OUTSIDE).get(pattern[at + 1], pattern[at:at + 2])
            at += 2
            continue
        if c == "-" and inside and (pattern[at + 1] == "]" or out[-1] == "[" or out[-2:] == "[^"): c = "\\-"
        if c == "[" and inside: c = "\\["
        elif c == "[": inside = True
        elif c == "]": inside = False
        out, at = out + c, at + 1
    return out


def strings(value, key=""):
    if isinstance(value, dict):
        for name, held in value.items(): yield from strings(held, name)
    elif isinstance(value, list):
        for held in value: yield from strings(held, key)
    elif isinstance(value, str) and key in ("command", "target", "unless"): yield value


for pattern in strings(tomllib.loads((repo / "rust/data/policy.default.toml").read_text())):
    if "\n" in pattern: continue
    pattern = pattern.replace("{options}", options)
    if "--common" in sys.argv and re.search(r"\(\?[^:]", pattern): continue
    print(posix(pattern) if len(sys.argv) > 1 else pattern)
