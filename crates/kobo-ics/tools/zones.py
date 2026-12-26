#!/usr/bin/env python3
"""Writes src/zones.txt: the rule each named time zone follows now.

Every compiled zone file ends in a line that says how the zone's clock moves
from its last recorded change onwards. Collecting those lines gives all the
zones in a few kilobytes, where the full histories would take hundreds.

    python3 tools/zones.py [/usr/share/zoneinfo] > src/zones.txt

The time zone database is in the public domain (https://www.iana.org/time-zones).
"""

import pathlib
import sys
from collections import defaultdict

folder = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else "/usr/share/zoneinfo")
version = (folder / "+VERSION").read_text().strip()
rules = defaultdict(list)
for path in sorted(folder.rglob("*")):
    name = path.relative_to(folder).as_posix()
    if not path.is_file() or name.startswith(("posix/", "right/", "posixrules")):
        continue
    data = path.read_bytes()
    if data[:4] != b"TZif" or name in ("Factory", "localtime"):
        continue
    rule = data.rstrip(b"\n").rsplit(b"\n", 1)[-1].decode("ascii")
    rules[rule].append(name)

print(f"# Time zone database {version}, public domain. Made by tools/zones.py.")
for rule in sorted(rules):
    print(rule, *rules[rule])
