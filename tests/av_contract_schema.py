"""Print the AV response allowlist from the checked-out SiYuan contract.
The Rust binary uses the checked-in data, never reads Go files at runtime.
"""
import json
from pathlib import Path
import re
import sys

kernel = Path(sys.argv[1])
types = {}
for path in sorted((kernel / "apicontract").glob("av*.go")):
    types.update(re.findall(r"type (\w+) struct \{(.*?)\n\}", path.read_text(), re.S))


def fields(name):
    for line in types[name].splitlines():
        if not line.strip() or line.strip().startswith("//"):
            continue
        if len(line.split()) == 1:
            yield from fields(line.strip().lstrip("*"))
            continue
        match = re.match(r'\s*\w+\s+([^\s]+)\s+`json:"([^"]+)"', line)
        if not match:
            raise ValueError(line)
        kind, spec = match.groups()
        key, _, option = spec.partition(",")
        if key != "-":
            assert option in ("", "omitempty")
            yield key, kind + ("?" if option else "")


todo = ["AVAttributeViewData"]
schema = {}
while todo:
    name = todo.pop()
    if name in schema or name in ("bool", "int", "int64", "string", "float64"):
        continue
    schema[name] = dict(fields(name))
    for kind in schema[name].values():
        todo.append(re.sub(r"map\[string\]|\[\]|[?*]", "", kind))
print("{")
print(",\n".join(f'  "{key}": ' + json.dumps(schema[key]) for key in sorted(schema)))
print("}")
