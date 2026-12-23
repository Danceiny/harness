#!/usr/bin/env python3
"""RSI-015 (#90): a small JSON Schema validator (draft 2020-12 subset) for the experiment's documents.

Standard library only: type, const, enum, required, properties, items, minItems, minimum, pattern,
oneOf, allOf and local $ref (#/$defs/...). Enough to hold the selection decision, the mapping, the
pilot ledger and the demonstration report to their versioned schema files.

CLI: python3 schema_check.py SCHEMA DOC [DOC ...]
"""
from __future__ import annotations

import json
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
SCHEMA_DIR = HERE / "schema"


def load_schema(name):
    path = SCHEMA_DIR / name
    return json.loads(path.read_text(encoding="utf-8"))


def _type_ok(value, expected):
    if expected == "object":
        return isinstance(value, dict)
    if expected == "array":
        return isinstance(value, list)
    if expected == "string":
        return isinstance(value, str)
    if expected == "integer":
        return isinstance(value, int) and not isinstance(value, bool)
    if expected == "number":
        return isinstance(value, (int, float)) and not isinstance(value, bool)
    if expected == "boolean":
        return isinstance(value, bool)
    if expected == "null":
        return value is None
    return True


def _resolve(ref, root):
    if not ref.startswith("#/"):
        raise ValueError(f"unsupported $ref {ref!r}")
    node = root
    for part in ref[2:].split("/"):
        node = node[part]
    return node


def validate(instance, schema, root=None, where="$"):
    root = schema if root is None else root
    problems = []
    if "$ref" in schema:
        target = _resolve(schema["$ref"], root)
        return validate(instance, target, root, where)
    if "allOf" in schema:
        for index, part in enumerate(schema["allOf"]):
            problems += validate(instance, part, root, where)
    if "oneOf" in schema:
        matches = 0
        for part in schema["oneOf"]:
            if not validate(instance, part, root, where):
                matches += 1
        if matches != 1:
            problems.append(f"{where}: matches {matches} of the oneOf branches (need exactly 1)")
    if "const" in schema and instance != schema["const"]:
        problems.append(f"{where}: expected const {schema['const']!r}, got {instance!r}")
    if "enum" in schema and instance not in schema["enum"]:
        problems.append(f"{where}: {instance!r} is not one of {schema['enum']}")
    if "type" in schema:
        types = schema["type"] if isinstance(schema["type"], list) else [schema["type"]]
        if not any(_type_ok(instance, t) for t in types):
            problems.append(f"{where}: expected type {schema['type']}, got {type(instance).__name__}")
            return problems
    if isinstance(instance, dict):
        for field in schema.get("required", []):
            if field not in instance:
                problems.append(f"{where}: missing required field {field!r}")
        for field, part in (schema.get("properties") or {}).items():
            if field in instance:
                problems += validate(instance[field], part, root, f"{where}.{field}")
    if isinstance(instance, list):
        if "minItems" in schema and len(instance) < schema["minItems"]:
            problems.append(f"{where}: {len(instance)} item(s) < minItems {schema['minItems']}")
        if "items" in schema:
            for index, item in enumerate(instance):
                problems += validate(item, schema["items"], root, f"{where}[{index}]")
    if isinstance(instance, (int, float)) and not isinstance(instance, bool):
        if "minimum" in schema and instance < schema["minimum"]:
            problems.append(f"{where}: {instance} < minimum {schema['minimum']}")
    if isinstance(instance, str):
        if "pattern" in schema and not re.search(schema["pattern"], instance):
            problems.append(f"{where}: {instance!r} does not match {schema['pattern']!r}")
    return problems


def main(argv=None):
    args = list(sys.argv[1:] if argv is None else argv)
    if len(args) < 2:
        print("usage: schema_check.py SCHEMA DOC [DOC ...]", file=sys.stderr)
        return 2
    schema = load_schema(args[0])
    problems = []
    for name in args[1:]:
        doc = json.loads(Path(name).read_text(encoding="utf-8"))
        found = validate(doc, schema)
        if found:
            problems += [f"{name}: {p}" for p in found]
        else:
            print(f"ok - {name} matches {schema.get('$id')}")
    for problem in problems:
        print(f"not ok - {problem}")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
