#!/usr/bin/env python3
"""Writes the licences of everything that becomes a part of Rowcomb for one system. Usage: scripts/notices.py <target>"""

import json
import pathlib
import subprocess
import sys

top = pathlib.Path(__file__).resolve().parent.parent
sys.stdout.reconfigure(encoding="utf-8", newline="\n")
command = ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", sys.argv[1]]
about = json.loads(subprocess.run(command, cwd=top, check=True, capture_output=True).stdout)
packages = {p["id"]: p for p in about["packages"]}
nodes = {n["id"]: n for n in about["resolve"]["nodes"]}

# What is only needed for tests isn't in the program.
open_, seen = [i for i, p in packages.items() if p["name"] == "rowcomb" and p["source"] is None], set()
while open_:
    one = open_.pop()
    if one in seen:
        continue
    seen.add(one)
    for d in nodes[one]["deps"]:
        if any(k["kind"] != "dev" for k in d["dep_kinds"]):
            open_.append(d["pkg"])

print("Rowcomb contains the work of others. These are their licences.\n")
texts: dict[str, list[str]] = {}
for p in sorted((packages[i] for i in seen if packages[i]["source"]), key=lambda p: (p["name"], p["version"])):
    folder = pathlib.Path(p["manifest_path"]).parent
    files = sorted(f for f in folder.iterdir() if f.is_file() and f.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE", "COPYRIGHT", "UNLICENSE")))
    print(f"{p['name']} {p['version']}: {p['license']}, {p['repository'] or 'https://crates.io/crates/' + p['name']}")
    for f in files:
        texts.setdefault(f.read_text(encoding="utf-8", errors="replace").strip(), []).append(p["name"])
preact = (top / "crates/rowcomb-serve/page/preact.license.txt").read_text(encoding="utf-8").strip()
print("preact: MIT, https://github.com/preactjs/preact")
texts.setdefault(preact, []).append("preact")
for text, names in sorted(texts.items(), key=lambda t: t[1]):
    print(f"\n{'=' * 80}\n{', '.join(sorted(set(names)))}\n{'=' * 80}\n\n{text}")
