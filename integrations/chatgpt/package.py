"""Build a submission archive from explicitly listed public files."""
import sys
from pathlib import Path
from zipfile import ZipFile, ZIP_DEFLATED

root = Path(__file__).resolve().parent
files = [".codex-plugin/plugin.json", ".mcp.json", "server.py", "skills/handoff/SKILL.md", "README.md"]
with ZipFile(sys.argv[1], "w", ZIP_DEFLATED) as archive:
    for name in files:
        archive.write(root / name, name)
    archive.write(root.parents[1] / "LICENSE", "LICENSE")
