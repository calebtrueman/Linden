#!/usr/bin/env python3
"""Writes Words.js: the texts of the lock screen and the login screen, out of the translations of Smooth.

    words.py <folder with the .qml files> <crates/core/src/lang>
"""
import json, pathlib, re, sys

screens, lang = map(pathlib.Path, sys.argv[1:])
keys = sorted({k for f in screens.rglob("*.qml") for k in re.findall(r'Words\.tr\("([^"]+)"\)', f.read_text())})
all = {}
for f in sorted(lang.glob("*.txt")):
    if f.stem == "en":
        continue
    texts = dict(line.split(" = ", 1) for line in f.read_text().splitlines() if " = " in line)
    missing = [k for k in keys if k not in texts]
    if missing:
        sys.exit(f"{f.name}: no translation of {missing}")
    all[f.stem] = {k: texts[k] for k in keys}
print(f""".pragma library
// Made by words.py.
const all = {json.dumps(all, ensure_ascii=False, indent=1)};
const name = Qt.locale().name.replace("-", "_");
const own = all[name.startsWith("zh") ? (/TW|HK|MO|Hant/.test(name) ? "zh-tw" : "zh-cn") : name.split("_")[0]] || {{}};
function tr(en) {{ return own[en] || en; }}""")
