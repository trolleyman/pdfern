#!/usr/bin/python3
"""Writes the licences of everything PDFern contains to crates/app/assets/licences.txt, which the app shows.
To be run again when dependencies change."""
import collections, json, os, re, subprocess

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
run = lambda *command: subprocess.run(command, cwd=ROOT, capture_output=True, text=True, check=True).stdout

used = set(run("cargo", "tree", "-p", "pdfern-app", "-e", "normal", "--target", "all", "--prefix", "none", "--format", "{p}").split("\n"))
used = {tuple(line.split(" ")[:2]) for line in used if line}
packages = json.loads(run("cargo", "metadata", "--format-version", "1"))["packages"]
packages = [p for p in packages if (p["name"], "v" + p["version"]) in used and not p["name"].startswith("pdfern")]

texts = collections.defaultdict(set)
without = []
for p in packages:
    folder = os.path.dirname(p["manifest_path"])
    files = [f for f in sorted(os.listdir(folder)) if re.match(r"(?i)(licen[cs]e|copying|notice|copyright|unlicense)", f) and os.path.isfile(os.path.join(folder, f))]
    # One is enough where there is a choice, and the MIT licence is the shortest.
    mit = [f for f in files if "mit" in f.lower()]
    if mit and " AND " not in (p["license"] or ""):
        files = mit + [f for f in files if "notice" in f.lower()]
    name = f'{p["name"]} {p["version"]}'
    if not files:
        authors = ", ".join(re.sub(r"\s*<.*?>", "", a) for a in p["authors"]) or "its authors"
        without.append(f'{name} ({p["license"]}), by {authors}' + (f', {p["repository"]}' if p["repository"] else ""))
    for f in files:
        with open(os.path.join(folder, f), encoding="utf-8", errors="replace") as file:
            text = "\n".join(line.rstrip() for line in file.read().strip().replace("\r", "").replace("\f", "").split("\n"))
        texts[text].add(name)


def read(path):
    with open(os.path.join(ROOT, path), encoding="utf-8", errors="replace") as file:
        return file.read().strip()


parts = [
    "PDFern\n\n" + read("LICENSE"),
    "Text recognition models\n\n" + read("crates/app/assets/ocr/README.md"),
    "Parts of the PDF library\n\n" + read("crates/pdf/third_party/README.md"),
]
for folder, _, files in sorted(os.walk(os.path.join(ROOT, "crates/pdf"))):
    parts += [f"{os.path.relpath(os.path.join(folder, f), ROOT)}\n\n" + read(os.path.join(folder, f)) for f in sorted(files) if f.upper().startswith("LICENSE")]
for text, names in sorted(texts.items(), key=lambda t: min(t[1])):
    parts.append(", ".join(sorted(names)) + "\n\n" + text)
parts.append("Without a text of their own\n\n" + "\n".join(sorted(without)))
line = "\n\n" + "-" * 80 + "\n\n"
# Long lines would be cut off in the app.
wrapped = []
for row in line.join(parts).split("\n"):
    while len(row) > 110:
        at = row.rfind(" ", 0, 110)
        at = at if at > 0 else 110
        wrapped.append(row[:at])
        row = row[at:].lstrip()
    wrapped.append(row)
with open(os.path.join(ROOT, "crates/app/assets/licences.txt"), "w", encoding="utf-8") as file:
    file.write("\n".join(wrapped) + "\n")
print(len(packages), "packages,", len(texts), "texts,", len(without), "without")
others = sorted({p["license"] or "none" for p in packages if not re.search("MIT|Apache|BSD|Zlib|ISC|Unicode|CC0|Unlicense", p["license"] or "none")})
print("to look at:", others)
