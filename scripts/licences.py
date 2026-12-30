#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.12"
# ///
"""Writes the licences of everything PDFrond contains to crates/app/assets/licences.txt, which the app shows.
To be run again when dependencies change."""
import json, os, re, subprocess

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
run = lambda *command: subprocess.run(command, cwd=ROOT, capture_output=True, text=True, check=True).stdout

used = set(run("cargo", "tree", "-p", "pdfrond-app", "-e", "normal", "--target", "all", "--prefix", "none", "--format", "{p}").split("\n"))
used = {tuple(line.split(" ")[:2]) for line in used if line}
packages = json.loads(run("cargo", "metadata", "--format-version", "1"))["packages"]
packages = [p for p in packages if (p["name"], "v" + p["version"]) in used and not p["name"].startswith("pdfrond")]

texts = []


def add(text):
    """The number of a text, which is only there once. Long lines would be cut off in the app."""
    rows = []
    for row in text.strip().replace("\r", "").replace("\f", "").split("\n"):
        row = row.rstrip()
        while len(row) > 110:
            at = row.rfind(" ", 0, 110)
            at = at if at > 0 else 110
            rows.append(row[:at])
            row = row[at:].lstrip()
        rows.append(row)
    text = "\n".join(rows)
    if text not in texts:
        texts.append(text)
    return str(texts.index(text))


def read(path):
    with open(os.path.join(ROOT, path), encoding="utf-8", errors="replace") as file:
        return file.read()


def short(licence):
    """What the app shows beside a name. Where there is a choice, the first of these is taken."""
    if " AND " in licence:
        return "Several"
    choices = re.split(r" OR |/| / ", licence.strip("()"))
    choices = [c.strip() for c in choices]
    chosen = next((c for c in ["MIT", "Apache-2.0", "BSD-3-Clause", "Zlib", "Unlicense"] if c in choices), choices[0])
    return {"Apache-2.0": "Apache 2.0", "BSD-3-Clause": "BSD", "BSD-2-Clause": "BSD", "Unicode-3.0": "Unicode"}.get(chosen, chosen)


rows = [
    ("PDFrond", "MIT", [add(read("LICENSE"))]),
    ("ocrs model", "CC BY-SA 4.0", [add(read("crates/app/assets/ocr/README.md"))]),
    ("PaddleOCR model", "Apache 2.0", [add(read("crates/app/assets/ocr/README.md")), add(read("crates/app/assets/ocr/LICENSE-APACHE"))]),
    ("English dictionaries", "Several", [add(read("crates/app/assets/spelling/COPYRIGHT.txt"))]),
]
borrowed = read("crates/pdfrond/third_party/README.md")
for folder, _, files in sorted(os.walk(os.path.join(ROOT, "crates/pdfrond"))):
    borrowed += "".join("\n\n" + "-" * 80 + "\n\n" + read(os.path.join(folder, f)) for f in sorted(files) if f.upper().startswith("LICENSE"))
rows.append(("Fonts and tables of the PDF library", "Various", [add(borrowed)]))
for p in sorted(packages, key=lambda p: (p["name"].lower(), p["version"])):
    folder = os.path.dirname(p["manifest_path"])
    files = [f for f in sorted(os.listdir(folder)) if re.match(r"(?i)(licen[cs]e|copying|notice|copyright|unlicense)", f) and os.path.isfile(os.path.join(folder, f))]
    licence = p["license"] or "See text"
    # One is enough where there is a choice.
    wanted = {"MIT": "mit", "Apache 2.0": "apache"}.get(short(licence))
    fitting = [f for f in files if wanted and wanted in f.lower()]
    if fitting:
        files = fitting + [f for f in files if "notice" in f.lower() and f not in fitting]
    found = []
    for f in files:
        with open(os.path.join(folder, f), encoding="utf-8", errors="replace") as file:
            found.append(add(file.read()))
    if not found:
        authors = ", ".join(re.sub(r"\s*<.*?>", "", a) for a in p["authors"])
        found = [add("\n".join(filter(None, [f'{p["name"]} {p["version"]}', authors, p["repository"], f"Licence: {licence}"])))]
    rows.append((f'{p["name"]} {p["version"]}', short(licence), found))

# A line for each: the name, the licence, and which of the texts below belong to it.
with open(os.path.join(ROOT, "crates/app/assets/licences.txt"), "w", encoding="utf-8") as file:
    file.write("\n".join("\t".join([name, licence, ",".join(found)]) for name, licence, found in rows))
    file.write("".join("\n\f\n" + text for text in texts) + "\n")
print(len(rows), "rows,", len(texts), "texts")
others = sorted({p["license"] or "none" for p in packages if not re.search("MIT|Apache|BSD|Zlib|ISC|Unicode|CC0|Unlicense", p["license"] or "none")})
print("to look at:", others)
