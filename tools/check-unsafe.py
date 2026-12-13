#!/usr/bin/env python3
import json
import pathlib
import re
import subprocess
import sys

root = pathlib.Path(__file__).resolve().parent.parent
meta = json.loads(subprocess.run(
    ["cargo", "metadata", "--format-version", "1", "--locked"],
    cwd=root, check=True, capture_output=True, text=True).stdout)

members = set(meta["workspace_members"])
failures = []

for pkg in meta["packages"]:
    if pkg["id"] not in members:
        continue
    for target in pkg["targets"]:
        src = pathlib.Path(target["src_path"])
        if "#![forbid(unsafe_code)]" not in src.read_text(encoding="utf-8"):
            failures.append(f"{pkg['name']}: {src.relative_to(root)} lacks #![forbid(unsafe_code)]")

listed = set(re.findall(r"^\|\s*`([^`]+)`", (root / "UNSAFE.md").read_text(encoding="utf-8"), re.M))
unsafe_word = re.compile(r"\bunsafe\s*(\{|fn|impl|trait|extern)")

for pkg in meta["packages"]:
    if pkg["id"] in members:
        continue
    pkg_dir = pathlib.Path(pkg["manifest_path"]).parent
    uses_unsafe = any(unsafe_word.search(f.read_text(encoding="utf-8", errors="ignore"))
                      for f in pkg_dir.rglob("*.rs"))
    if uses_unsafe and pkg["name"] not in listed:
        failures.append(f"dependency {pkg['name']} {pkg['version']} uses unsafe and is not listed in UNSAFE.md")

for line in failures:
    print(line)
print(f"{len(failures)} problem(s)")
sys.exit(1 if failures else 0)
