"""Check language files against English (app/ui/lang/en.json).

Usage:  python app/tools/check_translations.py            (all languages)
        python app/tools/check_translations.py de         (one language)

Reports, per language:
  missing      lines not translated yet (the app shows English for these; fine, just incomplete)
  extra        keys English doesn't have (typos in a key, or lines removed from English)
  placeholders {words} that differ from English (these MUST match, or text shows wrongly)
Also checks that every language file is listed in languages.json and vice versa.
Exit code 1 if there are errors (extra keys, placeholder mismatches, invalid JSON, unlisted files).
"""
import json
import os
import re
import sys

LANG_DIR = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "ui", "lang")
PH = re.compile(r"\{[a-z_]+\}")


def load(name):
    with open(os.path.join(LANG_DIR, name), encoding="utf-8") as f:
        return json.load(f)


def strings(d):
    return {k: v for k, v in d.items() if not k.startswith("_") and isinstance(v, str)}


en = strings(load("en.json"))
listed = {k for k in load("languages.json") if not k.startswith("_")}
files = {f[:-5] for f in os.listdir(LANG_DIR) if f.endswith(".json") and f != "languages.json"}
only = sys.argv[1:] or sorted(files - {"en"})
errors = 0

for code in sorted(files ^ listed):
    where = "has no line in languages.json" if code in files else "is in languages.json but has no file"
    print(f"ERROR {code}: {where}")
    errors += 1

for code in only:
    try:
        tr = strings(load(f"{code}.json"))
    except (OSError, json.JSONDecodeError) as e:
        print(f"ERROR {code}: cannot read {code}.json: {e}")
        errors += 1
        continue
    missing = [k for k in en if k not in tr]
    extra = [k for k in tr if k not in en]
    bad_ph = [k for k in tr if k in en and sorted(PH.findall(tr[k])) != sorted(PH.findall(en[k]))]
    done = len(en) - len(missing)
    print(f"{code}: {done}/{len(en)} lines translated ({100 * done // len(en)}%)")
    for k in missing:
        print(f"  missing      {k}")
    for k in extra:
        print(f"  ERROR extra  {k}")
    for k in bad_ph:
        print(f"  ERROR placeholders  {k}: English has {PH.findall(en[k])}, this has {PH.findall(tr[k])}")
    errors += len(extra) + len(bad_ph)

if not only:
    print("Only English so far. Nothing to check.")
sys.exit(1 if errors else 0)
