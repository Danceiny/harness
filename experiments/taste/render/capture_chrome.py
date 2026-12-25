#!/usr/bin/env python3
"""Record render descriptors for the synthetic fixture pages using a local headless Chrome.

Run manually on a machine that has Chrome / Chrome for Testing (NOT in tests, NOT in CI, NOT in
`make verify`). The offline probe and every test only read the descriptors this writes.

    python3 -B experiments/taste/render/capture_chrome.py
    python3 -B experiments/taste/render/capture_chrome.py --browser /path/to/chrome-headless-shell

What it records, per renderable fixture page (`fixture/descriptors/<page_id>.json`):
  * `captured_with`: browser name, version, headless mode, viewport, DPR, platform;
  * per probe-relevant element: bounding rect, Chrome computed styles (display, visibility,
    opacity, position, z-index, backdrop-filter, background-color, background-image, border,
    box-shadow, border-radius), paint state (hit-test visible fraction), backdrop state (DOM
    layers below, gradient/url richness), and pixel evidence:
      - `blur_changed_fraction`: fraction of sampled pixels inside the surface whose colour
        changes when `backdrop-filter` is removed (a real blur that is rendered);
      - `alpha_delta`: mean per-channel difference between the screenshot as rendered and one
        where the surface's background alpha is forced to 1 (a real translucent surface);
      - `backdrop_stddev`: standard-deviation of luma of the page with surfaces hidden, sampled
        inside the surface rect (is there varying content behind it to blur / show through);
  * `pixel_samples`: a few concrete sample pixels (x, y, rgb) for the case cards.

No PNG is committed (only the JSON descriptors and a small verification summary).
Standard library only; Python 3.9 compatible. Offline: it only loads local file:// pages into a
local browser; no network, no accounts, no cookies.
"""
from __future__ import annotations

import argparse
import json
import os
import shutil
import struct
import subprocess
import sys
import tempfile
import time
import zlib
from datetime import datetime, timezone

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from common import (  # noqa: E402
    FIXTURE_DIR, SCHEMA_DESCRIPTOR, SCHEMA_CHROME_EVIDENCE, canonical_short, sha256_hex, read_json, write_json,
)

DESCRIPTOR_DIR = os.path.join(FIXTURE_DIR, "descriptors")
EVIDENCE_PATH = os.path.join(HERE, "chrome_verification.json")

DEFAULT_CANDIDATES = [
    os.path.expanduser("~/Library/Caches/ms-playwright/chromium_headless_shell-1228/chrome-headless-shell-mac-arm64/chrome-headless-shell"),
    os.path.expanduser("~/Library/Caches/ms-playwright/chromium-1228/chrome-mac-arm64/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing"),
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
]

PROBE_SCRIPT = r"""
<script>
(function () {
  function nums(v) { return v; }
  var out = {innerWidth: window.innerWidth, innerHeight: window.innerHeight, dpr: window.devicePixelRatio || 1,
             scrollWidth: document.documentElement.scrollWidth, scrollHeight: document.documentElement.scrollHeight,
             supportsBackdropFilter: CSS.supports('backdrop-filter', 'blur(1px)') || CSS.supports('-webkit-backdrop-filter', 'blur(1px)'),
             elements: []};
  var nodes = document.querySelectorAll('[data-probe], [id]');
  for (var i = 0; i < nodes.length; i++) {
    var el = nodes[i];
    var cs = getComputedStyle(el);
    var r = el.getBoundingClientRect();
    var item = {tag: el.tagName.toLowerCase(), id: el.id || '', probe: el.getAttribute('data-probe'),
      classes: Array.prototype.slice.call(el.classList), rect: {x: r.left, y: r.top, width: r.width, height: r.height},
      computed: {display: cs.display, visibility: cs.visibility, opacity: cs.opacity, position: cs.position,
        zIndex: cs.zIndex, backdropFilter: cs.backdropFilter || cs.webkitBackdropFilter || 'none',
        backgroundColor: cs.backgroundColor, backgroundImage: cs.backgroundImage,
        border: cs.borderTopWidth + ' ' + cs.borderTopStyle + ' ' + cs.borderTopColor,
        boxShadow: cs.boxShadow, borderRadius: cs.borderRadius, overflow: cs.overflow},
      parentProbe: null};
    var p = el.parentElement;
    while (p) { if (p.getAttribute && p.getAttribute('data-probe')) { item.parentProbe = p.getAttribute('data-probe'); break; } p = p.parentElement; }
    out.elements.push(item);
  }
  var pre = document.createElement('pre');
  pre.id = '__t06_probe__';
  pre.textContent = JSON.stringify(out);
  document.body.appendChild(pre);
})();
</script>
"""


# --- tiny stdlib PNG decoder ---

def read_png(path):
    """Return (width, height, channels, rows) where rows[y] is a bytes object of RGB(A) pixels."""
    data = open(path, "rb").read()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError("not a PNG: %s" % path)
    pos = 8
    width = height = bit_depth = color_type = None
    idat = []
    while pos < len(data):
        length = struct.unpack(">I", data[pos:pos + 4])[0]
        kind = data[pos + 4:pos + 8]
        body = data[pos + 8:pos + 8 + length]
        pos += 12 + length
        if kind == b"IHDR":
            width, height, bit_depth, color_type, _, _, interlace = struct.unpack(">IIBBBBB", body)
            if bit_depth != 8 or interlace != 0 or color_type not in (2, 6):
                raise ValueError("unsupported PNG format (depth %s, type %s, interlace %s)" % (bit_depth, color_type, interlace))
        elif kind == b"IDAT":
            idat.append(body)
        elif kind == b"IEND":
            break
    channels = 3 if color_type == 2 else 4
    raw = zlib.decompress(b"".join(idat))
    stride = width * channels
    rows = []
    prev = bytearray(stride)
    at = 0
    for _ in range(height):
        filter_type = raw[at]
        at += 1
        line = bytearray(raw[at:at + stride])
        at += stride
        if filter_type == 1:
            for i in range(channels, stride):
                line[i] = (line[i] + line[i - channels]) & 0xFF
        elif filter_type == 2:
            for i in range(stride):
                line[i] = (line[i] + prev[i]) & 0xFF
        elif filter_type == 3:
            for i in range(stride):
                left = line[i - channels] if i >= channels else 0
                line[i] = (line[i] + ((left + prev[i]) >> 1)) & 0xFF
        elif filter_type == 4:
            for i in range(stride):
                a = line[i - channels] if i >= channels else 0
                b = prev[i]
                c = prev[i - channels] if i >= channels else 0
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                pred = a if (pa <= pb and pa <= pc) else (b if pb <= pc else c)
                line[i] = (line[i] + pred) & 0xFF
        elif filter_type != 0:
            raise ValueError("unknown PNG filter %r" % filter_type)
        rows.append(bytes(line))
        prev = line
    return width, height, channels, rows


def pixel(rows, channels, x, y):
    row = rows[y]
    i = x * channels
    return (row[i], row[i + 1], row[i + 2])


def luma(rgb):
    return 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]


# --- invoking the browser ---

def run_browser(browser, html_path, extra_css=None, dump_dom=False, screenshot=None, viewport=(1280, 800), timeout=60):
    """Run one headless invocation. Returns (returncode, stdout_text, elapsed_ms)."""
    work = tempfile.mkdtemp(prefix="t06-chrome-")
    try:
        html = open(html_path, encoding="utf-8").read()
        used = html
        if dump_dom:
            used = html.replace("</body>", PROBE_SCRIPT + "</body>")
        if extra_css:
            used = used.replace("</head>", "<style>%s</style></head>" % extra_css)
        target = os.path.join(work, "page.html")
        with open(target, "w", encoding="utf-8") as handle:
            handle.write(used)
        cmd = [
            browser, "--no-sandbox", "--disable-gpu", "--hide-scrollbars",
            "--no-first-run", "--no-default-browser-check", "--disable-extensions",
            "--disable-background-networking", "--disable-sync", "--metrics-recording-only",
            "--user-data-dir=" + os.path.join(work, "profile"),
            "--window-size=%d,%d" % viewport,
            "--force-device-scale-factor=1",
            "--virtual-time-budget=1500",
        ]
        if dump_dom:
            cmd.append("--dump-dom")
        if screenshot:
            cmd.append("--screenshot=" + screenshot)
        cmd.append("file://" + target)
        started = time.time()
        proc = subprocess.run(cmd, capture_output=True, timeout=timeout)
        elapsed_ms = int((time.time() - started) * 1000)
        out = proc.stdout.decode("utf-8", "replace")
        return proc.returncode, out, elapsed_ms
    finally:
        shutil.rmtree(work, ignore_errors=True)


def extract_probe(dom_text):
    marker = '<pre id="__t06_probe__">'
    start = dom_text.find(marker)
    if start < 0:
        raise RuntimeError("probe <pre> not found in dumped DOM")
    start += len(marker)
    end = dom_text.find("</pre>", start)
    raw = dom_text[start:end]
    raw = raw.replace("&quot;", '"').replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">")
    return json.loads(raw)


def browser_version(browser):
    proc = subprocess.run([browser, "--version"], capture_output=True, timeout=20)
    return (proc.stdout or proc.stderr).decode("utf-8", "replace").strip()


def browser_name(browser):
    lower = browser.lower()
    if "headless-shell" in lower or "headless_shell" in lower:
        return "chrome-headless-shell"
    if "chrome" in lower:
        return "chrome"
    return os.path.basename(browser)


def choose_browser(explicit):
    if explicit:
        return explicit
    for candidate in DEFAULT_CANDIDATES:
        if os.path.isfile(candidate) and os.access(candidate, os.X_OK):
            return candidate
    return None


# --- one page ---

def sample_points(x, y, w, h, nx=12, ny=8):
    """Grid of sample points strictly inside a rect (clamped to the viewport)."""
    pts = []
    if w <= 0 or h <= 0:
        return pts
    for iy in range(ny):
        for ix in range(nx):
            px = int(x + (ix + 0.5) * w / nx)
            py = int(y + (iy + 0.5) * h / ny)
            if 0 <= px < 1280 and 0 <= py < 800:
                pts.append((px, py))
    return pts


NO_BLUR_CSS = "* { backdrop-filter: none !important; -webkit-backdrop-filter: none !important; }"


def opaque_alpha_css(elements):
    """Force each probe surface's declared background alpha to 1 (same RGB) to measure alpha."""
    rules = []
    for el in elements:
        if el.get("probe") != "surface" or not el.get("id"):
            continue
        rgba = parse_rgba(el["computed"].get("background-color"))
        if rgba is None or rgba[3] >= 1.0:
            continue
        rules.append("#%s { background-color: rgba(%d, %d, %d, 1) !important; }" % (el["id"], rgba[0], rgba[1], rgba[2]))
    return " ".join(rules)


def hide_surfaces_css(elements):
    selectors = []
    for el in elements:
        if el.get("probe") == "surface" and el.get("id"):
            selectors.append("#%s" % el["id"])
    if not selectors:
        return ""
    return "%s { visibility: hidden !important; }" % ", ".join(selectors)


def parse_rgba(text):
    import re
    match = re.match(r"^rgba?\(([^)]+)\)$", (text or "").strip())
    if not match:
        return None
    parts = [p.strip() for p in match.group(1).split(",")]
    if len(parts) < 3:
        return None
    try:
        r, g, b = [int(round(float(p))) for p in parts[:3]]
        a = float(parts[3]) if len(parts) >= 4 else 1.0
    except ValueError:
        return None
    return (r, g, b, a)


def capture_page(browser, browser_desc, item, viewport=(1280, 800), keep_png_dir=None):
    html_path = os.path.join(FIXTURE_DIR, item["file"])
    work = tempfile.mkdtemp(prefix="t06-shots-")
    try:
        base_png = os.path.join(work, "base.png")
        rc, dom, ms = run_browser(browser, html_path, dump_dom=True, screenshot=base_png, viewport=viewport)
        if rc != 0 or not os.path.isfile(base_png):
            raise RuntimeError("base capture failed for %s (rc=%s)" % (item["page_id"], rc))
        dom_data = extract_probe(dom)
        width, height, channels, base_rows = read_png(base_png)
        if (width, height) != tuple(viewport):
            raise RuntimeError("screenshot is %dx%d, expected %s" % (width, height, viewport))

        elements = dom_data["elements"]
        # element computed styles: normalise the browser's colours into rgba(...) text
        for el in elements:
            comp = el["computed"]
            comp["background-color"] = comp.pop("backgroundColor")
            comp["background-image"] = comp.pop("backgroundImage")
            comp["backdrop-filter"] = comp.pop("backdropFilter")
            comp["border-radius"] = comp.pop("borderRadius")
            comp["box-shadow"] = comp.pop("boxShadow")
            comp["z-index"] = comp.pop("zIndex")
            el["computed"] = comp

        # no-blur screenshot
        noblur_png = os.path.join(work, "noblur.png")
        rc_nb, _, _ = run_browser(browser, html_path, extra_css=NO_BLUR_CSS, screenshot=noblur_png, viewport=viewport)
        nb_rows = read_png(noblur_png)[3] if rc_nb == 0 and os.path.isfile(noblur_png) else None

        # opaque-alpha screenshot (only when some surface declares alpha < 1)
        alpha_css = opaque_alpha_css(elements)
        noalpha_png = os.path.join(work, "noalpha.png")
        na_rows = None
        if alpha_css:
            rc_na, _, _ = run_browser(browser, html_path, extra_css=alpha_css, screenshot=noalpha_png, viewport=viewport)
            if rc_na == 0 and os.path.isfile(noalpha_png):
                na_rows = read_png(noalpha_png)[3]

        # hidden-surfaces screenshot: what is behind each surface
        hide_css = hide_surfaces_css(elements)
        nosurf_png = os.path.join(work, "nosurface.png")
        ns_rows = None
        if hide_css:
            rc_ns, _, _ = run_browser(browser, html_path, extra_css=hide_css, screenshot=nosurf_png, viewport=viewport)
            if rc_ns == 0 and os.path.isfile(nosurf_png):
                ns_rows = read_png(nosurf_png)[3]

        for el in elements:
            el["pixel_evidence"] = measure_pixels(el, base_rows, nb_rows, na_rows, ns_rows, channels, viewport)
            el["dom_backdrop"] = dom_backdrop(dom_data, el)

        descriptor = {
            "schema": SCHEMA_DESCRIPTOR,
            "page_id": item["page_id"],
            "file_digest": sha256_hex(open(html_path, encoding="utf-8").read())[:16],
            "synthetic": True,
            "source": "real_headless_chrome",
            "captured_with": browser_desc,
            "viewport": {"width": viewport[0], "height": viewport[1], "dpr": 1},
            "document": {
                "inner_width": dom_data["innerWidth"], "inner_height": dom_data["innerHeight"],
                "scroll_width": dom_data["scrollWidth"], "scroll_height": dom_data["scrollHeight"],
                "supports_backdrop_filter": dom_data["supportsBackdropFilter"],
            },
            "elements": [
                {
                    "tag": el["tag"], "id": el["id"], "probe": el["probe"], "classes": el["classes"],
                    "rect": el["rect"], "computed": el["computed"], "parent_probe": el["parentProbe"],
                    "pixel_evidence": el["pixel_evidence"], "dom_backdrop": el["dom_backdrop"],
                }
                for el in elements
            ],
            "capture_ms": ms,
        }
        descriptor["descriptor_digest"] = canonical_short(descriptor)
        if keep_png_dir:
            os.makedirs(keep_png_dir, exist_ok=True)
            shutil.copy(base_png, os.path.join(keep_png_dir, item["page_id"] + ".png"))
        return descriptor
    finally:
        shutil.rmtree(work, ignore_errors=True)


def measure_pixels(el, base_rows, nb_rows, na_rows, ns_rows, channels, viewport):
    """Pixel evidence inside a surface rect (all screenshots are RGB 1280x800)."""
    rect = el["rect"]
    x, y, w, h = rect["x"], rect["y"], rect["width"], rect["height"]
    pts = sample_points(x, y, w, h)
    out = {
        "samples": len(pts),
        "in_viewport_fraction": round(len(pts) / 96.0, 4) if w > 0 and h > 0 else 0.0,
        "blur_changed_fraction": 0.0,
        "alpha_delta": 0.0,
        "backdrop_stddev": 0.0,
        "backdrop_mean": None,
        "sample_pixels": [],
    }
    if not pts:
        return out
    if nb_rows is not None:
        changed = 0
        for (px, py) in pts:
            a = pixel(base_rows, channels, px, py)
            b = pixel(nb_rows, channels, px, py)
            if abs(a[0] - b[0]) + abs(a[1] - b[1]) + abs(a[2] - b[2]) > 6:
                changed += 1
        out["blur_changed_fraction"] = round(changed / float(len(pts)), 4)
    if na_rows is not None:
        total = 0.0
        for (px, py) in pts:
            a = pixel(base_rows, channels, px, py)
            b = pixel(na_rows, channels, px, py)
            total += (abs(a[0] - b[0]) + abs(a[1] - b[1]) + abs(a[2] - b[2])) / 3.0
        out["alpha_delta"] = round(total / len(pts), 2)
    if ns_rows is not None:
        lumas = [luma(pixel(ns_rows, channels, px, py)) for (px, py) in pts]
        mean = sum(lumas) / len(lumas)
        var = sum((v - mean) ** 2 for v in lumas) / len(lumas)
        out["backdrop_stddev"] = round(var ** 0.5, 2)
        out["backdrop_mean"] = [round(sum(pixel(ns_rows, channels, px, py)[c] for (px, py) in pts) / len(pts), 1) for c in range(3)]
    # a few concrete sample pixels (corners-inset + centre) for the case cards
    samples = []
    for fx, fy in ((0.25, 0.25), (0.5, 0.5), (0.75, 0.75)):
        px = int(x + fx * w)
        py = int(y + fy * h)
        if 0 <= px < viewport[0] and 0 <= py < viewport[1]:
            samples.append({"x": px, "y": py, "rgb": list(pixel(base_rows, channels, px, py))})
    out["sample_pixels"] = samples
    return out


def dom_backdrop(dom_data, el):
    """DOM layer summary beneath a probe element (from the screenshot-time DOM snapshot)."""
    rect = el["rect"]
    below = []
    if rect["width"] <= 0 or rect["height"] <= 0:
        return {"below_ids": [], "gradient_below": False, "opaque_cover": False, "surface_count": 0}
    for other in dom_data["elements"]:
        if other is el or other["id"] == "" or other["id"] == el["id"]:
            continue
        r = other["rect"]
        if r["width"] <= 0 or r["height"] <= 0:
            continue
        # overlap with the element's centre point
        cx = rect["x"] + rect["width"] / 2.0
        cy = rect["y"] + rect["height"] / 2.0
        if r["x"] <= cx <= r["x"] + r["width"] and r["y"] <= cy <= r["y"] + r["height"]:
            if other["id"].startswith("bg-"):
                below.append({"id": other["id"], "gradient": other["computed"].get("background-image", "none") not in ("none", "")})
            elif other["id"] == "scrim":
                below.append({"id": other["id"], "gradient": False})
    return {
        "below": below,
        "gradient_below": any(b.get("gradient") for b in below),
        "has_scrim": any(b["id"] == "scrim" for b in below),
    }


def capture_all(browser, out_dir=None, viewport=(1280, 800)):
    manifest = read_json(os.path.join(FIXTURE_DIR, "pages.json"))
    version = browser_version(browser)
    name = browser_name(browser)
    started = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    browser_desc = {
        "tool": "experiments/taste/render/capture_chrome.py",
        "browser": name,
        "browser_version": version,
        "headless": "new",
        "os": "%s %s" % (os.uname().sysname, os.uname().machine),
        "viewport": {"width": viewport[0], "height": viewport[1], "dpr": 1},
        "captured_at": started,
        "note": "Captured once on the author's machine; the offline probe and tests read the recorded descriptors only and never launch a browser.",
    }
    out_dir = out_dir or DESCRIPTOR_DIR
    os.makedirs(out_dir, exist_ok=True)
    results = []
    for item in manifest["pages"]:
        if item.get("expected_class") == "not_glass" and item.get("synthetic_outcome"):
            continue  # failed / timeout: no descriptor
        if item.get("authorized") is False:
            continue  # unauthorized: never rendered
        descriptor = capture_page(browser, browser_desc, item, viewport=viewport)
        write_json(os.path.join(out_dir, item["page_id"] + ".json"), descriptor)
        results.append(descriptor)
        print("captured %s (%d elements, %d ms)" % (item["page_id"], len(descriptor["elements"]), descriptor["capture_ms"]))
    return browser_desc, results


def build_evidence(browser_desc, descriptors):
    """Compact verification summary: browser version, counts, and the pixel checks per page."""
    rows = []
    for descriptor in descriptors:
        surfaces = [el for el in descriptor["elements"] if el.get("probe") == "surface"]
        row = {"page_id": descriptor["page_id"], "surfaces": []}
        for el in surfaces:
            pe = el["pixel_evidence"]
            row["surfaces"].append({
                "id": el["id"],
                "coverage": round((el["rect"]["width"] * el["rect"]["height"]) / (1280.0 * 800.0), 4),
                "blur_changed_fraction": pe["blur_changed_fraction"],
                "alpha_delta": pe["alpha_delta"],
                "backdrop_stddev": pe["backdrop_stddev"],
                "sample_pixels": pe["sample_pixels"],
            })
        rows.append(row)
    doc = {
        "schema": SCHEMA_CHROME_EVIDENCE,
        "synthetic": True,
        "captured_with": browser_desc,
        "descriptors": len(descriptors),
        "pages": rows,
    }
    doc["evidence_digest"] = canonical_short(doc)
    return doc


def main(argv=None):
    parser = argparse.ArgumentParser(description="Record render descriptors with local headless Chrome (manual, not CI)")
    parser.add_argument("--browser", default=None, help="path to a Chrome / Chrome for Testing / chrome-headless-shell binary")
    parser.add_argument("--out", default=DESCRIPTOR_DIR)
    args = parser.parse_args(argv)
    browser = choose_browser(args.browser)
    if not browser:
        print("no Chrome binary found; nothing captured", file=sys.stderr)
        return 1
    print("browser: %s" % browser_version(browser))
    browser_desc, descriptors = capture_all(browser, out_dir=args.out)
    if os.path.abspath(args.out) == os.path.abspath(DESCRIPTOR_DIR):
        evidence = build_evidence(browser_desc, descriptors)
        write_json(EVIDENCE_PATH, evidence)
        print("wrote %d descriptors and chrome_verification.json (digest %s)" % (len(descriptors), evidence["evidence_digest"][:12]))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
