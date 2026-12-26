#!/usr/bin/env python3
"""Sensitive-content detection, offline and standard-library only (ORG-X1, issue #159).

This mirrors the checks the binary's `sensitive.rs` (#235, `rsi/235-export-redact`, not on main
when this experiment was written) performs before a task bundle leaves the machine. The point of
the copy is that an org export must scan its own payload too, and the scan must be testable
offline without the binary: same shapes, same "name the kind and where, never the value" rule.

What is looked for:
  * a mainland China mobile number (`1[3-9]` followed by nine digits, with or without `86`);
  * an 18-digit mainland China resident ID (a plausible birth date in it);
  * a private key (`-----BEGIN ... PRIVATE KEY-----`);
  * keys with a known prefix: AKIA... (AWS), sk-... (API keys), sk_live_.../sk_test_... (Stripe),
    ghp_... (GitHub), xox...-... (Slack), AIza... (Google), a JSON Web Token;
  * a high-entropy token: 32+ chars of token characters, mixed case + digit, not pure hex, not a path,
    entropy >= 4.5 bits/char below 40 chars, >= 4.2 from 40 up.

Base64 runs inside text are decoded and read too. A finding never carries the matched value: only
the pattern id, its label and the place (field path / file name + line).
"""
import base64
import hashlib
import math
import re

PATTERNS = [
    ("private-key", "private key (PEM)", re.compile(r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY[A-Z ]*-----"), False),
    ("aws-access-key", "AWS access key id", re.compile(r"(?:AKIA|ASIA|AIDA|AROA|AIPA|ANPA|ANVA)[0-9A-Z]{16}"), True),
    ("api-key", "API key (sk-…)", re.compile(r"sk-[A-Za-z0-9_-]{16,}"), True),
    ("stripe-key", "Stripe secret key", re.compile(r"sk_(?:live|test)_[A-Za-z0-9]{16,}"), True),
    ("github-token", "GitHub token", re.compile(r"gh[pousr]_[A-Za-z0-9]{20,}"), True),
    ("slack-token", "Slack token", re.compile(r"xox[abprs]-[A-Za-z0-9-]{10,}"), True),
    ("google-api-key", "Google API key", re.compile(r"AIza[0-9A-Za-z_-]{35}"), True),
    ("jwt", "JSON Web Token", re.compile(r"eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}"), True),
]
PHONE = re.compile(r"(?:86)?1[3-9][0-9]{9}")
ID18 = re.compile(r"[1-9][0-9]{16}[0-9Xx]")
TOKEN_CHARS = set("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789+/=_-")
BASE64_CHARS = TOKEN_CHARS | {"="}


def wordish(ch):
    return ch is not None and (ch.isalnum() or ch == "_")


def at_boundary(text, start, end):
    before = text[start - 1] if start > 0 else None
    after = text[end] if end < len(text) else None
    return not wordish(before) and not wordish(after)


def plausible_cn_id(text):
    if len(text) != 18:
        return False
    try:
        year, month, day = int(text[6:10]), int(text[10:12]), int(text[12:14])
    except ValueError:
        return False
    return 1900 <= year <= 2099 and 1 <= month <= 12 and 1 <= day <= 31


def entropy(text):
    if not text:
        return 0.0
    counts = {}
    for ch in text:
        counts[ch] = counts.get(ch, 0) + 1
    total = float(len(text))
    return sum(-(count / total) * math.log2(count / total) for count in counts.values())


def high_entropy_token(run):
    if len(run) < 32 or run.startswith("/"):
        return False
    lower = sum(1 for c in run if "a" <= c <= "z")
    upper = sum(1 for c in run if "A" <= c <= "Z")
    digit = sum(1 for c in run if "0" <= c <= "9")
    hex_only = all(c in "0123456789abcdefABCDEF" for c in run)
    if lower == 0 or upper == 0 or digit == 0 or hex_only:
        return False
    length = float(len(run))
    if lower / length < 0.2 or upper / length < 0.2:
        return False
    score = entropy(run)
    return score >= (4.5 if len(run) < 40 else 4.2)


def _b64decode(run):
    if len(run) < 8 or not all(c in BASE64_CHARS for c in run):
        return None
    normalized = run.replace("-", "+").replace("_", "/")
    trimmed = normalized.rstrip("=")
    if len(trimmed) % 4 == 1:
        return None
    padded = trimmed + "=" * ((4 - len(trimmed) % 4) % 4)
    try:
        return base64.b64decode(padded, validate=False)
    except Exception:
        return None


def _as_text(raw):
    if not raw or len(raw) < 4:
        return None
    try:
        text = raw.decode("utf-8")
    except UnicodeDecodeError:
        return None
    total = len(text)
    if total == 0:
        return None
    readable = 0
    for ch in text:
        code = ord(ch)
        if ch.isprintable() or ch in "\n\r\t" or 0x4E00 <= code <= 0x9FFF or 0x3000 <= code <= 0x303F or 0xFF00 <= code <= 0xFFEF:
            readable += 1
    if readable / float(total) < 0.95:
        return None
    return text


def _record(findings, seen, pattern, label, place, matched):
    digest = hashlib.sha256(("%s\0%s\0%s" % (pattern, place, matched)).encode("utf-8")).hexdigest()[:12]
    fid = "S-" + digest
    if fid not in seen:
        seen.add(fid)
        findings.append({"id": fid, "pattern": pattern, "label": label, "place": place})


def _scan_line(place, line_no, line, findings, seen, decoded=False):
    suffix = " (base64)" if decoded else ""
    at = "%s line %d%s" % (place, line_no, suffix)
    spans = []
    for pid, label, regex, boundary in PATTERNS:
        for hit in regex.finditer(line):
            start, end = hit.span()
            if boundary and not at_boundary(line, start, end):
                continue
            spans.append((start, end))
            _record(findings, seen, pid, label, at, hit.group(0))
    for hit in PHONE.finditer(line):
        start, end = hit.span()
        if not at_boundary(line, start, end):
            continue
        spans.append((start, end))
        _record(findings, seen, "cn-phone", "mainland China mobile number", at, hit.group(0))
    for hit in ID18.finditer(line):
        start, end = hit.span()
        if not at_boundary(line, start, end) or not plausible_cn_id(hit.group(0)):
            continue
        spans.append((start, end))
        _record(findings, seen, "cn-id", "mainland China resident ID number", at, hit.group(0))
    i = 0
    n = len(line)
    while i < n:
        if line[i] not in TOKEN_CHARS:
            i += 1
            continue
        start = i
        while i < n and line[i] in TOKEN_CHARS:
            i += 1
        run = line[start:i]
        if not decoded:
            raw = _b64decode(run)
            text = _as_text(raw) if raw is not None else None
            if text is not None and text.strip():
                _scan_line(place, line_no, text, findings, seen, True)
                continue
        overlaps = any(start < b and i > a for a, b in spans)
        if not overlaps and high_entropy_token(run):
            _record(findings, seen, "high-entropy-token", "high-entropy token", at, run)


def scan_text(place, text, findings=None):
    """Scan text line by line; returns the findings list (never the values)."""
    if findings is None:
        findings = []
    seen = set(f["id"] for f in findings)
    for index, line in enumerate(text.splitlines()):
        _scan_line(place, index + 1, line, findings, seen, False)
    return findings


def scan_value(path, value, findings=None):
    if findings is None:
        findings = []
    if isinstance(value, str):
        scan_text(path, value, findings)
    elif isinstance(value, list):
        for index, item in enumerate(value):
            scan_value("%s[%d]" % (path, index), item, findings)
    elif isinstance(value, dict):
        for key in sorted(value):
            child = key if not path else "%s.%s" % (path, key)
            scan_value(child, value[key], findings)
    return findings
