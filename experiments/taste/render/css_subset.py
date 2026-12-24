"""Offline CSS/DOM parser for the synthetic fixture subset.

It does not run a browser. It parses the fixture HTML (a small, well-formed subset: one <style>
block, elements with id/class/data-probe/style attributes, no nested CSS media queries) into a
node tree, an id -> declaration map, and computes the handful of layout facts the render probe
needs, assuming the declared desktop viewport (1280x800 by default).

Supported selectors (the fixture vocabulary only): tag, .class, #id, `tag.class`, descendant
`a b`, and comma-separated selector lists. Properties used: position, left/top/right/bottom,
width/height, z-index, display, visibility, opacity, overflow, background, background-color,
background-image, backdrop-filter, -webkit-backdrop-filter, border, border-radius, box-shadow,
saturate()/blur() inside backdrop-filter, rgba()/hsla()/hex colors.

The parser refuses unknown input shapes with RenderError("unsupported_html") rather than guessing.
"""
from __future__ import annotations

import re

from common import RenderError

TAG_RE = re.compile(r"<([a-zA-Z][\w-]*)([^>]*)>")
ATTR_RE = re.compile(r'([\w:-]+)\s*=\s*"([^"]*)"')
STYLE_BLOCK_RE = re.compile(r"<style[^>]*>(.*?)</style>", re.DOTALL | re.IGNORECASE)
VOID = {"meta", "link", "br", "hr", "img", "input", "source", "area", "base", "col", "embed", "param", "track", "wbr"}
SKIP_TEXT = {"style", "script", "title"}

DECL_RE = re.compile(r"([\w-]+)\s*:\s*([^;]+)")
CLASS_RE = re.compile(r"^([a-z][\w-]*)?(?:\.([\w-]+))?(?:#([\w-]+))?$")


class Node(object):
    __slots__ = ("tag", "attrs", "children", "parent", "text", "index", "depth")

    def __init__(self, tag, attrs, parent, depth, index):
        self.tag = tag
        self.attrs = attrs
        self.children = []
        self.parent = parent
        self.text = []
        self.index = index
        self.depth = depth

    def classes(self):
        return [c for c in (self.attrs.get("class") or "").split() if c]

    def node_id(self):
        return self.attrs.get("id") or ""

    def text_content(self):
        parts = list(self.text)
        for child in self.children:
            parts.append(child.text_content())
        return " ".join(" ".join(parts).split())


def parse_html(html):
    """Parse fixture HTML into a root Node. Raises RenderError on malformed input."""
    if not isinstance(html, str) or not html.strip():
        raise RenderError("unsupported_html", "empty HTML")
    if html.count("<style") > 1:
        raise RenderError("unsupported_html", "more than one <style> block is outside the fixture subset")
    root = Node("#document", {}, None, 0, 0)
    stack = [root]
    counter = [1]
    pos = 0
    # Strip comments up front.
    html = re.sub(r"<!--.*?-->", "", html, flags=re.DOTALL)
    while pos < len(html):
        lt = html.find("<", pos)
        if lt < 0:
            stack[-1].text.append(html[pos:])
            break
        if lt > pos:
            text = html[pos:lt]
            if stack[-1].tag not in SKIP_TEXT:
                stack[-1].text.append(text)
        if html.startswith("<!", lt):
            gt = html.find(">", lt)
            if gt < 0:
                raise RenderError("unsupported_html", "unterminated doctype/comment")
            pos = gt + 1
            continue
        if html.startswith("</", lt):
            gt = html.find(">", lt)
            name = html[lt + 2:gt].strip().lower()
            if len(stack) == 1 or stack[-1].tag != name:
                raise RenderError("unsupported_html", "unbalanced closing tag </%s> at %d" % (name, lt))
            stack.pop()
            pos = gt + 1
            continue
        match = TAG_RE.match(html, lt)
        if not match:
            raise RenderError("unsupported_html", "bad tag at offset %d" % lt)
        raw_tag = match.group(1)
        tag = raw_tag.lower()
        attr_text = match.group(2)
        self_closing = attr_text.rstrip().endswith("/")
        if self_closing:
            attr_text = attr_text.rstrip()[:-1]
        attrs = {}
        for key, value in ATTR_RE.findall(attr_text):
            attrs[key.lower()] = value
        parent = stack[-1]
        node = Node(tag, attrs, parent, parent.depth + 1, counter[0])
        counter[0] += 1
        parent.children.append(node)
        if tag in VOID or self_closing:
            pos = match.end()
            continue
        if html.startswith("</", match.end()):
            # explicit empty element
            close = html.find(">", match.end())
            close_name = html[match.end() + 2:close].strip().lower()
            if close_name != tag:
                raise RenderError("unsupported_html", "mismatched empty element <%s></%s>" % (tag, close_name))
            pos = close + 1
            continue
        stack.append(node)
        pos = match.end()
    if len(stack) != 1:
        raise RenderError("unsupported_html", "unclosed element <%s>" % stack[-1].tag)
    return root


def parse_css(text):
    """Parse CSS text into a list of (selector_list, declarations) preserving order."""
    rules = []
    cleaned = re.sub(r"/\*.*?\*/", "", text or "", flags=re.DOTALL)
    for match in re.finditer(r"([^{}]+)\{([^{}]*)\}", cleaned):
        selectors = [s.strip() for s in match.group(1).split(",") if s.strip()]
        declarations = {}
        for prop, value in DECL_RE.findall(match.group(2)):
            declarations[prop.strip().lower()] = value.strip()
        for selector in selectors:
            rules.append((selector, declarations))
    return rules


def _matches_simple(node, simple):
    match = CLASS_RE.match(simple)
    if not match:
        return False
    tag, cls, node_id = match.groups()
    if tag and node.tag != tag:
        return False
    if cls and cls not in node.classes():
        return False
    if node_id and node.node_id() != node_id:
        return False
    return True


def selector_matches(node, selector):
    parts = selector.split()
    if not parts or not _matches_simple(node, parts[-1]):
        return False
    current = node.parent
    for part in reversed(parts[:-1]):
        found = False
        while current is not None:
            if _matches_simple(current, part):
                found = True
                current = current.parent
                break
            current = current.parent
        if not found:
            return False
    return True


def specificity(selector):
    tag = cls = ids = 0
    for part in selector.split():
        match = CLASS_RE.match(part)
        if not match:
            continue
        t, c, i = match.groups()
        tag += 1 if t else 0
        cls += 1 if c else 0
        ids += 1 if i else 0
    return (ids, cls, tag)


def computed_style(node, rules):
    """Apply matching rules in (specificity, source order); inline style wins."""
    matched = []
    for order, (selector, declarations) in enumerate(rules):
        if selector_matches(node, selector):
            matched.append((specificity(selector), order, declarations))
    matched.sort(key=lambda item: (item[0], item[1]))
    style = {}
    for _, _, declarations in matched:
        style.update(declarations)
    inline = node.attrs.get("style")
    if inline:
        for prop, value in DECL_RE.findall(inline):
            style[prop.strip().lower()] = value.strip()
    return style


def parse_px(value, default=0.0):
    if value is None:
        return default
    value = value.strip()
    if value.endswith("px"):
        return float(value[:-2])
    if value in ("0", "auto", ""):
        return default
    if value.endswith("%"):
        return None  # caller resolves percentages against the viewport
    match = re.match(r"^-?\d+(?:\.\d+)?$", value)
    if match:
        return float(value)
    return None


def parse_length(value, basis, default=None):
    """px or % of basis -> float; None when the value is not a simple length."""
    if value is None:
        return default
    value = value.strip()
    if value.endswith("%"):
        num = parse_px(value[:-1] + "px")
        return None if num is None else num / 100.0 * basis
    if value.endswith("px"):
        return parse_px(value)
    if value in ("0",):
        return 0.0
    return default


def parse_color(value):
    """Return {'r','g','b','a'} for hex/rgb/rgba/hsla/named colours; None when not a colour."""
    if value is None:
        return None
    text = value.strip().lower()
    if text in ("transparent",):
        return {"r": 0, "g": 0, "b": 0, "a": 0.0}
    if text in ("white",):
        return {"r": 255, "g": 255, "b": 255, "a": 1.0}
    if text in ("black",):
        return {"r": 0, "g": 0, "b": 0, "a": 1.0}
    if text.startswith("#"):
        hexpart = text[1:]
        if len(hexpart) in (3, 4):
            hexpart = "".join(ch * 2 for ch in hexpart)
        if len(hexpart) == 6:
            return {"r": int(hexpart[0:2], 16), "g": int(hexpart[2:4], 16), "b": int(hexpart[4:6], 16), "a": 1.0}
        if len(hexpart) == 8:
            return {"r": int(hexpart[0:2], 16), "g": int(hexpart[2:4], 16), "b": int(hexpart[4:6], 16), "a": int(hexpart[6:8], 16) / 255.0}
        return None
    match = re.match(r"^rgba?\(([^)]+)\)$", text)
    if match:
        parts = [p.strip() for p in match.group(1).replace("/", ",").split(",")]
        if len(parts) < 3:
            return None
        try:
            r, g, b = [int(round(float(p))) for p in parts[:3]]
            a = 1.0
            if len(parts) >= 4:
                last = parts[3]
                a = float(last[:-1]) / 100.0 if last.endswith("%") else float(last)
            return {"r": r, "g": g, "b": b, "a": max(0.0, min(1.0, a))}
        except ValueError:
            return None
    match = re.match(r"^hsla?\(([^)]+)\)$", text)
    if match:
        parts = [p.strip() for p in match.group(1).replace("/", ",").split(",")]
        if len(parts) < 3:
            return None
        try:
            h = float(parts[0].rstrip("deg")) % 360.0
            s = float(parts[1].rstrip("%")) / 100.0
            light = float(parts[2].rstrip("%")) / 100.0
            a = 1.0
            if len(parts) >= 4:
                last = parts[3]
                a = float(last[:-1]) / 100.0 if last.endswith("%") else float(last)
        except ValueError:
            return None
        c = (1 - abs(2 * light - 1)) * s
        x = c * (1 - abs((h / 60.0) % 2 - 1))
        m = light - c / 2
        if h < 60:
            rp, gp, bp = c, x, 0
        elif h < 120:
            rp, gp, bp = x, c, 0
        elif h < 180:
            rp, gp, bp = 0, c, x
        elif h < 240:
            rp, gp, bp = 0, x, c
        elif h < 300:
            rp, gp, bp = x, 0, c
        else:
            rp, gp, bp = c, 0, x
        return {"r": int(round((rp + m) * 255)), "g": int(round((gp + m) * 255)), "b": int(round((bp + m) * 255)), "a": max(0.0, min(1.0, a))}
    return None


def backdrop_filter_features(value):
    """Parse a backdrop-filter value into {'blur_px': float, 'saturate': float|None, 'raw': str}."""
    if not value or value.strip().lower() == "none":
        return {"blur_px": 0.0, "saturate": None, "raw": value or ""}
    blur = 0.0
    saturate = None
    for fn in re.finditer(r"(blur|saturate)\(([^)]+)\)", value):
        name, arg = fn.group(1), fn.group(2).strip()
        if name == "blur":
            num = parse_px(arg.replace("rem", "px")) if not arg.endswith("%") else None
            if num is not None:
                blur += num
        elif name == "saturate":
            if arg.endswith("%"):
                saturate = float(arg[:-1]) / 100.0
            else:
                try:
                    saturate = float(arg)
                except ValueError:
                    pass
    return {"blur_px": blur, "saturate": saturate, "raw": value.strip()}


def background_layers(style):
    """Number of visible background layers: background-image gradients count as layers,
    plus the background-color as one layer when its alpha > 0."""
    image = style.get("background-image") or style.get("background") or ""
    color = style.get("background-color") or ""
    if not color and style.get("background") and not style["background"].strip().startswith(("linear-gradient", "radial-gradient", "repeating")):
        color = style["background"]
    layers = 0
    if image and image.strip().lower() != "none":
        # gradient functions and url() each count
        gradients = re.findall(r"(?:repeating-)?(?:linear|radial|conic)-gradient\s*\(", image)
        urls = re.findall(r"url\s*\(", image)
        layers += len(gradients) + len(urls)
        if not gradients and not urls:
            layers += 1
    col = parse_color(color)
    if col is not None and col["a"] > 0:
        layers += 1
    return layers


def has_border_highlight(style):
    border = (style.get("border") or "").strip().lower()
    shadow = (style.get("box-shadow") or "").lower()
    if border and border != "none":
        return True
    if shadow and shadow != "none":
        return "inset" in shadow or "highlight" in shadow
    return False


def corner_radius_bucket(style):
    raw = style.get("border-radius")
    if not raw:
        return "none"
    first = raw.split()[0]
    value = parse_length(first, 1.0, default=None)
    if value is None:
        if first.endswith("%"):
            pct = float(first[:-1])
            return "pill" if pct >= 40 else ("large" if pct >= 16 else "small")
        return "unknown"
    if value <= 0:
        return "none"
    if value < 8:
        return "small"
    if value < 24:
        return "medium"
    if value < 48:
        return "large"
    return "pill"


def palette_temperature_bucket(style):
    """Rough warm/cool bucket from the background colour's hue (fixture vocabulary only)."""
    color = parse_color(style.get("background-color") or style.get("background") or "")
    if color is None:
        return "neutral"
    r, g, b = color["r"], color["g"], color["b"]
    if abs(r - g) < 12 and abs(g - b) < 12 and abs(r - b) < 12:
        return "neutral"
    if r >= b and r >= g:
        return "warm"
    if b >= r and b >= g:
        return "cool"
    return "neutral"


def layout_document(root, rules, viewport):
    """Compute the bounding box and visibility-affecting properties of every element with an
    id or a data-probe attribute. Returns a list of node views in document order.

    Geometry is resolved for the fixture subset: absolutely positioned boxes with left/top and
    px or vw/vh/% widths and heights; static boxes get zero-size (not probe targets). Percentage
    lengths resolve against the viewport (explicit px on `body` and `.backdrop` rules is the
    fixture style).
    """
    vw, vh = float(viewport[0]), float(viewport[1])
    out = []

    def walk(node):
        for child in node.children:
            if child.tag in SKIP_TEXT:
                continue
            style = computed_style(child, rules)
            if child.node_id() or "data-probe" in child.attrs:
                position = (style.get("position") or "static").strip().lower()
                display = (style.get("display") or "block").strip().lower()
                visibility = (style.get("visibility") or "visible").strip().lower()
                opacity = 1.0
                try:
                    opacity = float(style.get("opacity", "1"))
                except ValueError:
                    opacity = 1.0
                w_raw = style.get("width")
                h_raw = style.get("height")
                if w_raw is None and display in ("inline",) and position == "static":
                    width = height = 0.0
                else:
                    if w_raw is not None and w_raw.strip().endswith("vw"):
                        width = float(w_raw.strip()[:-2]) / 100.0 * vw
                    else:
                        width = parse_length(w_raw, vw, default=0.0) or 0.0
                    h_raw_s = (h_raw or "").strip()
                    if h_raw_s.endswith("vh"):
                        height = float(h_raw_s[:-2]) / 100.0 * vh
                    else:
                        height = parse_length(h_raw, vh, default=0.0) or 0.0
                left = parse_length(style.get("left"), vw, default=0.0) or 0.0
                top = parse_length(style.get("top"), vh, default=0.0) or 0.0
                if style.get("right") is not None and style.get("left") is None and width > 0:
                    right = parse_length(style.get("right"), vw, default=0.0) or 0.0
                    left = vw - right - width
                if style.get("bottom") is not None and style.get("top") is None and height > 0:
                    bottom = parse_length(style.get("bottom"), vh, default=0.0) or 0.0
                    top = vh - bottom - height
                if position == "static" and child.tag in ("body", "html"):
                    width, height = vw, vh
                z_index = 0
                z_raw = style.get("z-index")
                if z_raw is not None:
                    try:
                        z_index = int(z_raw)
                    except ValueError:
                        z_index = 0
                out.append({
                    "index": child.index,
                    "tag": child.tag,
                    "id": child.node_id(),
                    "probe": child.attrs.get("data-probe"),
                    "classes": child.classes(),
                    "style": style,
                    "rect": {"x": left, "y": top, "width": width, "height": height},
                    "display": display,
                    "visibility": visibility,
                    "opacity": opacity,
                    "z_index": z_index,
                    "position": position,
                    "text": child.text_content(),
                    "depth": child.depth,
                    "parent_probe": _nearest_probe(child.parent),
                    "modal_ancestor": _has_modal_ancestor(child.parent),
                })
            walk(child)

    walk(root)
    return out


def _has_modal_ancestor(node):
    current = node
    while current is not None:
        if current.attrs.get("data-probe") == "modal":
            return True
        current = current.parent
    return False


def _nearest_probe(node):
    current = node
    while current is not None:
        if current.attrs.get("data-probe"):
            return current.attrs["data-probe"]
        current = current.parent
    return None


def node_style_map(root, rules):
    """Precompute computed style for every element (used to resolve ancestor display/visibility)."""
    out = {}

    def walk(node):
        for child in node.children:
            if child.tag in SKIP_TEXT:
                continue
            out[child.index] = computed_style(child, rules)
            walk(child)

    walk(root)
    return out


def effective_hidden(node, style_map):
    """True when the node or any ancestor is display:none, visibility:hidden or opacity:0."""
    current = node
    while current is not None and current.tag not in ("#document",):
        style = style_map.get(current.index)
        if style is not None:
            if (style.get("display") or "block").strip().lower() == "none":
                return "display_none"
            if (style.get("visibility") or "visible").strip().lower() in ("hidden", "collapse"):
                return "visibility_hidden"
            try:
                if float(style.get("opacity", "1")) <= 0.0:
                    return "opacity_zero"
            except ValueError:
                pass
        current = current.parent
    return None


def inspect_html(html, viewport=(1280, 800)):
    """Parse HTML and return {'nodes': [...], 'viewport': [w, h], 'style_map': {...}}.

    Each node carries: id, tag, probe, classes, style, rect, display, visibility, opacity,
    z_index, position, text, index, depth, hidden_reason (from ancestors).
    """
    root = parse_html(html)
    style_match = STYLE_BLOCK_RE.search(html)
    rules = parse_css(style_match.group(1)) if style_match else []
    style_map = node_style_map(root, rules)
    nodes = layout_document(root, rules, viewport)
    for node in nodes:
        # recompute hidden state including ancestors through the index map
        hidden = None
        current = _node_by_index(root, node["index"])
        probe = current
        while probe is not None and probe.tag not in ("#document",):
            style = style_map.get(probe.index)
            if style is not None:
                if (style.get("display") or "block").strip().lower() == "none":
                    hidden = hidden or "display_none"
                elif (style.get("visibility") or "visible").strip().lower() in ("hidden", "collapse"):
                    hidden = hidden or "visibility_hidden"
                else:
                    try:
                        if float(style.get("opacity", "1")) <= 0.0:
                            hidden = hidden or "opacity_zero"
                    except ValueError:
                        pass
            probe = probe.parent
        node["hidden_reason"] = hidden
    return {"nodes": nodes, "viewport": [int(viewport[0]), int(viewport[1])], "style_map": style_map}


def _node_by_index(root, index):
    stack = [root]
    while stack:
        node = stack.pop()
        if node.index == index:
            return node
        stack.extend(node.children)
    return None
