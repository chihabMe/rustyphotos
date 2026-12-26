"""Lists the Rust packages inside the program with their licences.

    cargo metadata --format-version 1 --locked | python tools/notices.py > assets/packages.txt
"""
import json, sys

meta = json.load(sys.stdin)
own = set(meta["workspace_members"])
for p in sorted(meta["packages"], key=lambda p: (p["name"], p["version"])):
    if p["id"] not in own:
        print(f'{p["name"]} {p["version"]}  {p["license"] or "see its page"}  {p["repository"] or ""}'.rstrip())
