#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.12"
# ///
"""Downloads the public test files into corpus/<suite>/: PDFs, and also pictures, Word and PowerPoint files.

    scripts/fetch-corpus.py [suite...]    all of them if none is named
    scripts/fetch-corpus.py major         only makes the links in corpus/major again

With WORK=<folder>, the clones and archives stay there for the next time.

CORPUS.md says where they are from and what their licences are. The files are not trusted: this only copies regular files of these kinds
out of the pinned commits, and never runs anything of those repositories.
"""
import os, shutil, subprocess, sys, tarfile, tempfile, urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CORPUS = ROOT / "corpus"

# The workflows on GitHub read this one, for a file to try the app with.
PDFJS_COMMIT = "94483ba72639bf578df3d76622cb664e035483d8"
PDFBOX_COMMIT = "a4c0374c7d9d721c6199e612f765ea4965c00783"
HAYRO_COMMIT = "e189820e21fb499d20fd61977a6ed9099263a3cf"
PDFIUM_COMMIT = "8d9f8aba18d48f3433103eae6851cde525821a26"
POI_COMMIT = "7b4112e1e35af42d24374154c54f75b0ecc9bf32"
IMAGE_COMMIT = "1cd49b1aea1680dd64d73a2b7a84ac7dcba82f08"

# A few substantial documents, for looking through by hand.
MAJOR = {
    "book-352-pages": "pdfjs/freeculture.pdf",
    "childrens-book-55-pages": "pdfjs/pdkids.pdf",
    "manual-cweb": "pdfbox/pdfbox/src/test/resources/input/cweb.pdf",
    "paper-two-columns": "pdfjs/tracemonkey.pdf",
    "paper-highlighted": "pdfjs/highlights.pdf",
    "paper-review": "pdfjs/TAMReview.pdf",
    "slides": "hayro/tests/pdfs/custom/pdftc_100k_1894.pdf",
    "floor-plan": "pdfjs/22060_A1_01_Plans.pdf",
    "form-us-direct-deposit": "pdfbox/pdfbox/src/test/resources/org/apache/pdfbox/pdmodel/interactive/form/PDFBOX-3656-SF1199AEG (Complete).pdf",
    "form-russian": "pdfjs/issue12963.pdf",
    "form-french": "pdfjs/issue6127.pdf",
    "manual-persian": "hayro/tests/pdfs/custom/stream_jpx_1.pdf",
    "photos": "pdfjs/issue5481.pdf",
    "colour-chart": "pdfjs/calrgb.pdf",
    "standard-fonts": "pdfjs/standard_fonts.pdf",
    "slides-research-talk": "pptx/ca.ubc.cs.people_~emhill_presentations_HowWeRefactor.pptx",
    "slides-apache-talk": "pptx/2411-Performance_Up.pptx",
    "slides-tables-and-charts": "pptx/LIBRE_OFFICE-100610-0.pptx",
    "slides-diagram": "pptx/smartart-simple.pptx",
    "slides-bit-of-everything": "pptx/slides-1.pptx",
    "document-with-photos": "docx/bug59058.docx",
    "document-pictures": "docx/VariousPictures.docx",
    "document-footnotes": "docx/form_footnotes.docx",
    "document-drawing": "docx/drawing.docx",
    "document-headers": "docx/headerFooter.docx",
    "picture-cat": "images/jpg/progressive/cat.jpg",
    "picture-turned": "images/jpg/portrait_2.jpg",
    "picture-animated": "images/png/apng/ball.png",
    "picture-mandrill": "images/tiff/testsuite/mandrill.tiff",
    "picture-lossless": "images/webp/lossless_images/multi-color.webp",
    "picture-old-windows": "images/bmp/images/V5_24_Bit.bmp",
}


def checkout(work, name, url, commit, patterns=("*.pdf", "*.PDF")):
    """A clone with only one commit, and of that only the files that fit."""
    folder = work / name
    git = lambda *arguments: subprocess.run(["git", "-C", str(folder), *arguments], check=True)
    if not (folder / ".git").is_dir():
        folder.mkdir(parents=True, exist_ok=True)
        git("init", "-q")
        git("remote", "add", "origin", url)
    git("config", "core.symlinks", "false")
    git("sparse-checkout", "set", "--no-cone", *patterns)
    git("fetch", "-q", "--depth", "1", "--filter=blob:none", "origin", commit)
    git("-c", "advice.detachedHead=false", "checkout", "-q", "--force", commit)
    return folder


def install(suite, source, endings, more=()):
    """Replaces a suite with the files below a folder that end like that."""
    new = CORPUS / f"{suite}.new"
    shutil.rmtree(new, ignore_errors=True)
    new.mkdir(parents=True)
    for folder, folders, files in os.walk(source):
        folders[:] = [f for f in folders if f != ".git"]
        for name in files:
            file = Path(folder, name)
            if file.suffix.lower() in endings and file.is_file() and not file.is_symlink() and file.stat().st_size > 0:
                place = new / file.relative_to(source)
                place.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(file, place)
    for file in more:
        shutil.copyfile(file, new / file.name)
    shutil.rmtree(CORPUS / suite, ignore_errors=True)
    new.rename(CORPUS / suite)


def pdfjs(work):
    install("pdfjs", checkout(work, "pdfjs", "https://github.com/mozilla/pdf.js", PDFJS_COMMIT) / "test/pdfs", [".pdf"])


def pdfbox(work):
    # With the certificates that open some of them.
    install("pdfbox", checkout(work, "pdfbox", "https://github.com/apache/pdfbox", PDFBOX_COMMIT,
                               ("*.pdf", "*.PDF", "*.pfx", "*.p12")), [".pdf", ".pfx", ".p12"])


def hayro(work):
    install("hayro", checkout(work, "hayro", "https://github.com/LaurenzV/hayro", HAYRO_COMMIT), [".pdf"])


def pdfium(work):
    folder = work / "pdfium"
    shutil.rmtree(folder, ignore_errors=True)
    folder.mkdir(parents=True)
    url = f"https://pdfium.googlesource.com/pdfium/+archive/{PDFIUM_COMMIT}/testing/resources.tar.gz"
    with urllib.request.urlopen(url, timeout=120) as answer, tarfile.open(fileobj=answer, mode="r|gz") as archive:
        for member in archive:
            if member.isfile() and member.name.lower().endswith(".pdf"):
                archive.extract(member, folder, filter="data")
    install("pdfium", folder, [".pdf"])


# Those of the repository come along, which were made to have a bit of everything.
def pptx(work):
    folder = checkout(work, "poi-pptx", "https://github.com/apache/poi", POI_COMMIT, ["/test-data/slideshow/*.pptx"])
    install("pptx", folder / "test-data/slideshow", [".pptx"], (ROOT / "crates/office/samples").glob("*.pptx"))


def docx(work):
    folder = checkout(work, "poi-docx", "https://github.com/apache/poi", POI_COMMIT, ["/test-data/document/*.docx"])
    install("docx", folder / "test-data/document", [".docx"], (ROOT / "crates/office/samples").glob("*.docx"))


def images(work):
    folder = checkout(work, "image", "https://github.com/image-rs/image", IMAGE_COMMIT, ["/tests/images/**"])
    install("images", folder / "tests/images", [".png", ".jpg", ".jpeg", ".webp", ".gif", ".bmp", ".tif", ".tiff"])


SUITES = {suite.__name__: suite for suite in [pdfjs, pdfbox, hayro, pdfium, pptx, docx, images]}


def link_major():
    """The comparison skips links, so these do not count twice."""
    folder = CORPUS / "major"
    shutil.rmtree(folder, ignore_errors=True)
    folder.mkdir(parents=True)
    there = {name: file for name, file in MAJOR.items() if (CORPUS / file).is_file()}
    for name, file in there.items():
        (folder / (name + Path(file).suffix)).symlink_to(Path("..", file))
    missing = len(MAJOR) - len(there)
    print(f"  major: {len(there)} links" + (f", {missing} left out because their suite is not there" if missing else ""))


def size(folder):
    files = [f for f in folder.rglob("*") if f.is_file() and not f.is_symlink()]
    return f"{len(files)} files, {sum(f.stat().st_size for f in files) / 1e6:.0f} MB"


def main():
    wanted = sys.argv[1:] or list(SUITES)
    if unknown := [s for s in wanted if s not in SUITES and s != "major"]:
        sys.exit(f"unknown suite: {', '.join(unknown)}. There are: {', '.join(SUITES)}, major")
    failed = []
    with tempfile.TemporaryDirectory() as fresh:
        work = Path(os.environ.get("WORK") or fresh).resolve()
        for suite in (s for s in wanted if s != "major"):
            print("fetching", suite, flush=True)
            try:
                SUITES[suite](work)
                print(" ", size(CORPUS / suite))
            except (subprocess.CalledProcessError, OSError, tarfile.TarError) as error:
                print(f"FAILED: {suite}: {error}", file=sys.stderr)
                failed.append(suite)
    link_major()
    if failed:
        sys.exit(f"failed suites: {', '.join(failed)}")


if __name__ == "__main__":
    main()
