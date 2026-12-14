#!/usr/bin/env python3
import json
import pathlib
import subprocess
import sys

ALLOWED = {
    "lesslands-types": set(),
    "lesslands-proto": {"lesslands-types"},
    "lesslands-auth": {"lesslands-types"},
    "lesslands-world": {"lesslands-types"},
    "lesslands-worldgen": {"lesslands-types", "lesslands-world"},
    "lesslands-entity": {"lesslands-types", "lesslands-world"},
    "lesslands-storage": {"lesslands-types", "lesslands-world"},
    "lesslands-guard": {"lesslands-types", "lesslands-proto"},
    "lesslands-net": {"lesslands-types", "lesslands-proto", "lesslands-auth"},
    "lesslands-sim": {
        "lesslands-types",
        "lesslands-proto",
        "lesslands-world",
        "lesslands-guard",
        "lesslands-entity",
    },
    "lesslands-flood": {"lesslands-proto", "lesslands-net", "lesslands-auth"},
}

root = pathlib.Path(__file__).resolve().parent.parent
meta = json.loads(subprocess.run(
    ["cargo", "metadata", "--format-version", "1", "--no-deps", "--locked"],
    cwd=root, check=True, capture_output=True, text=True).stdout)

names = {p["name"] for p in meta["packages"]}
failures = []
for pkg in meta["packages"]:
    internal = {d["name"] for d in pkg["dependencies"] if d["name"] in names}
    if pkg["name"] == "lesslands-server":
        continue
    if pkg["name"] == "lesslands-plugin-api":
        if internal:
            failures.append(f"lesslands-plugin-api must not depend on {sorted(internal)}")
        continue
    if pkg["name"] not in ALLOWED:
        failures.append(f"{pkg['name']} has no rule in tools/check-deps.py")
        continue
    extra = internal - ALLOWED[pkg["name"]]
    if extra:
        failures.append(f"{pkg['name']} must not depend on {sorted(extra)}")

for line in failures:
    print(line)
print(f"{len(failures)} problem(s)")
sys.exit(1 if failures else 0)
