"""Generate the third-party license notices shown in Settings -> About -> Credits & Licenses.

Usage (from app/src-tauri):
    cargo metadata --format-version 1 --filter-platform x86_64-pc-windows-msvc > meta.json
    python ../tools/gen_licenses.py meta.json ../ui

Writes:
    ui/third-party-crates.json      [{name, version, license, repository, direct}] for every Rust crate in the app
    ui/third-party-licenses.txt     every crate's own LICENSE/COPYING/NOTICE files, identical texts merged
"""
import hashlib
import json
import os
import sys

meta_path, out_dir = sys.argv[1], sys.argv[2]
raw = open(meta_path, encoding="utf-8", errors="replace").read()
meta = json.loads(raw[raw.index("{"):])  # skip anything a wrapper script printed first

pkgs = {p["id"]: p for p in meta["packages"]}
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
root = meta["resolve"]["root"]

# walk normal (non-dev, non-build) dependencies only: what actually ends up in the app
seen, stack = set(), [root]
while stack:
    nid = stack.pop()
    if nid in seen:
        continue
    seen.add(nid)
    for d in nodes[nid]["deps"]:
        if any(k["kind"] is None for k in d["dep_kinds"]):
            stack.append(d["pkg"])
seen.discard(root)
direct = {d["pkg"] for d in nodes[root]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])}

crates = sorted((pkgs[i] for i in seen), key=lambda p: (p["name"].lower(), p["version"]))
LICENSE_PREFIXES = ("license", "licence", "copying", "notice", "copyright", "unlicense")

texts = {}  # sha -> (text, [crate labels])
missing = []
for p in crates:
    d = os.path.dirname(p["manifest_path"])
    files = sorted(f for f in os.listdir(d) if f.lower().startswith(LICENSE_PREFIXES) and os.path.isfile(os.path.join(d, f)))
    if not files:
        missing.append(p)
        continue
    for f in files:
        t = open(os.path.join(d, f), encoding="utf-8", errors="replace").read().strip().replace("\r\n", "\n")
        k = hashlib.sha256(t.encode()).hexdigest()
        texts.setdefault(k, (t, []))[1].append(f'{p["name"]} {p["version"]} ({f})')

json.dump(
    [{"name": p["name"], "version": p["version"], "license": p.get("license") or "see repository",
      "repository": p.get("repository") or "", "direct": p["id"] in direct} for p in crates],
    open(os.path.join(out_dir, "third-party-crates.json"), "w", encoding="utf-8"), indent=0)

with open(os.path.join(out_dir, "third-party-licenses.txt"), "w", encoding="utf-8") as o:
    o.write("Matrix Overlay includes the following open-source Rust crates.\n"
            "Each license text below is headed by the crates it applies to.\n\n")
    for t, who in sorted(texts.values(), key=lambda v: v[1][0].lower()):
        o.write("=" * 78 + "\n" + "Applies to: " + ", ".join(who) + "\n" + "-" * 78 + "\n" + t + "\n\n")
    if missing:
        o.write("=" * 78 + "\nCrates that ship no license file (license as declared in their Cargo.toml):\n")
        for p in missing:
            o.write(f'  {p["name"]} {p["version"]}: {p.get("license")}  {p.get("repository") or ""}\n')

print(f"{len(crates)} crates, {len(texts)} distinct license texts, {len(missing)} without a license file")
