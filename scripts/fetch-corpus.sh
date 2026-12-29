#!/usr/bin/env bash
# Download the public test corpus into corpus/<suite>/: PDFs, and also pictures, Word and PowerPoint files.
#
# usage: scripts/fetch-corpus.sh [suite...]     (default: all suites)
#        scripts/fetch-corpus.sh major          (only make the links in corpus/major again)
#   WORK=<dir>   where to put clones/archives (default: a fresh mktemp dir, removed on exit)
#
# Sources and licences are listed in scripts/CORPUS.md. The files are untrusted: this only copies
# regular files of these kinds out of the pinned commits and never runs anything from those repos.
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
corpus=$root/corpus

PDFJS_COMMIT=94483ba72639bf578df3d76622cb664e035483d8
PDFBOX_COMMIT=a4c0374c7d9d721c6199e612f765ea4965c00783
HAYRO_COMMIT=e189820e21fb499d20fd61977a6ed9099263a3cf
PDFIUM_COMMIT=8d9f8aba18d48f3433103eae6851cde525821a26
POI_COMMIT=7b4112e1e35af42d24374154c54f75b0ecc9bf32
IMAGE_COMMIT=1cd49b1aea1680dd64d73a2b7a84ac7dcba82f08

if [[ -n ${WORK:-} ]]; then
    mkdir -p "$WORK"
    WORK=$(cd "$WORK" && pwd)
else
    WORK=$(mktemp -d)
    trap 'rm -rf "$WORK"' EXIT
fi

# checkout <name> <url> <commit> [pattern...]: shallow blobless clone holding only these files, or else the *.pdf ones.
checkout() {
    local dir=$WORK/$1 url=$2 commit=$3
    shift 3
    [[ $# -gt 0 ]] || set -- '*.pdf' '*.PDF'
    if [[ ! -d $dir/.git ]]; then
        git init -q "$dir"
        git -C "$dir" remote add origin "$url"
    fi
    git -C "$dir" config core.symlinks false
    git -C "$dir" sparse-checkout set --no-cone "$@"
    git -C "$dir" fetch -q --depth 1 --filter=blob:none origin "$commit"
    git -C "$dir" -c advice.detachedHead=false checkout -q --force "$commit"
}

# install_files <suite> <source dir> <ending...>: replace corpus/<suite> with the files under the source dir that end like that.
install_files() {
    local dest=$corpus/$1 src=$2 rel end
    local names=(-false)
    for end in "${@:3}"; do names+=(-o -iname "*.$end"); done
    rm -rf "$dest.new"
    mkdir -p "$dest.new"
    while IFS= read -r -d '' rel; do
        # In steps that macOS knows too.
        mkdir -p "$(dirname "$dest.new/$rel")"
        install -m 0644 "$src/$rel" "$dest.new/$rel"
    done < <(cd "$src" && find . -name .git -prune -o -type f \( "${names[@]}" \) -size +0 -print0)
    rm -rf "$dest"
    mv "$dest.new" "$dest"
}

install_pdfs() { install_files "$1" "$2" pdf; }

fetch_pdfjs() {
    checkout pdfjs https://github.com/mozilla/pdf.js "$PDFJS_COMMIT"
    install_pdfs pdfjs "$WORK/pdfjs/test/pdfs"
}

fetch_pdfbox() {
    checkout pdfbox https://github.com/apache/pdfbox "$PDFBOX_COMMIT"
    install_pdfs pdfbox "$WORK/pdfbox"
}

fetch_hayro() {
    checkout hayro https://github.com/LaurenzV/hayro "$HAYRO_COMMIT"
    install_pdfs hayro "$WORK/hayro"
}

fetch_pdfium() {
    local url=https://pdfium.googlesource.com/pdfium/+archive/$PDFIUM_COMMIT/testing/resources.tar.gz
    rm -rf "$WORK/pdfium"
    mkdir -p "$WORK/pdfium"
    curl -sSfL --retry 3 "$url" -o "$WORK/pdfium.tar.gz"
    # The tar of macOS always knows wildcards, and does not have the option.
    local wildcards=--wildcards
    tar --version | grep -q bsdtar && wildcards=
    tar -xzf "$WORK/pdfium.tar.gz" -C "$WORK/pdfium" --no-same-owner $wildcards '*.pdf'
    install_pdfs pdfium "$WORK/pdfium"
}

# Those of the repository come along, which were made to have a bit of everything.
fetch_pptx() {
    checkout poi-pptx https://github.com/apache/poi "$POI_COMMIT" '/test-data/slideshow/*.pptx'
    install_files pptx "$WORK/poi-pptx/test-data/slideshow" pptx
    cp "$root"/crates/office/samples/*.pptx "$corpus/pptx/"
}

fetch_docx() {
    checkout poi-docx https://github.com/apache/poi "$POI_COMMIT" '/test-data/document/*.docx'
    install_files docx "$WORK/poi-docx/test-data/document" docx
    cp "$root"/crates/office/samples/*.docx "$corpus/docx/"
}

fetch_images() {
    checkout image https://github.com/image-rs/image "$IMAGE_COMMIT" '/tests/images/**'
    install_files images "$WORK/image/tests/images" png jpg jpeg webp gif bmp tif tiff
}

# Links to a few substantial documents, for looking through by hand. The comparison skips links, so they do not count twice.
link_major() {
    local name file missing=0
    rm -rf "$corpus/major"
    mkdir -p "$corpus/major"
    while read -r name file; do
        if [[ -f $corpus/$file ]]; then
            ln -s "../$file" "$corpus/major/$name.${file##*.}"
        else
            missing=$((missing + 1))
        fi
    done <<'END'
book-352-pages              pdfjs/freeculture.pdf
childrens-book-55-pages     pdfjs/pdkids.pdf
manual-cweb                 pdfbox/pdfbox/src/test/resources/input/cweb.pdf
paper-two-columns           pdfjs/tracemonkey.pdf
paper-highlighted           pdfjs/highlights.pdf
paper-review                pdfjs/TAMReview.pdf
slides                      hayro/tests/pdfs/custom/pdftc_100k_1894.pdf
floor-plan                  pdfjs/22060_A1_01_Plans.pdf
form-us-direct-deposit      pdfbox/pdfbox/src/test/resources/org/apache/pdfbox/pdmodel/interactive/form/PDFBOX-3656-SF1199AEG (Complete).pdf
form-russian                pdfjs/issue12963.pdf
form-french                 pdfjs/issue6127.pdf
manual-persian              hayro/tests/pdfs/custom/stream_jpx_1.pdf
photos                      pdfjs/issue5481.pdf
colour-chart                pdfjs/calrgb.pdf
standard-fonts              pdfjs/standard_fonts.pdf
slides-research-talk        pptx/ca.ubc.cs.people_~emhill_presentations_HowWeRefactor.pptx
slides-apache-talk          pptx/2411-Performance_Up.pptx
slides-tables-and-charts    pptx/LIBRE_OFFICE-100610-0.pptx
slides-diagram              pptx/smartart-simple.pptx
slides-bit-of-everything    pptx/slides-1.pptx
document-with-photos        docx/saut_page.docx
document-pictures           docx/VariousPictures.docx
document-footnotes          docx/form_footnotes.docx
document-drawing            docx/drawing.docx
document-headers            docx/headerFooter.docx
picture-cat                 images/jpg/progressive/cat.jpg
picture-turned              images/jpg/portrait_2.jpg
picture-animated            images/png/apng/ball.png
picture-mandrill            images/tiff/testsuite/mandrill.tiff
picture-lossless            images/webp/lossless_images/multi-color.webp
picture-old-windows         images/bmp/images/V5_24_Bit.bmp
END
    printf '  major: %s links' "$(find "$corpus/major" -type l | wc -l)"
    if [[ $missing -gt 0 ]]; then printf ', %s left out because their suite is not there' "$missing"; fi
    echo
}

suites=("$@")
[[ ${#suites[@]} -gt 0 ]] || suites=(pdfjs pdfbox hayro pdfium pptx docx images)

failed=()
for suite in "${suites[@]}"; do
    case $suite in
        pdfjs|pdfbox|hayro|pdfium|pptx|docx|images|major) ;;
        *) echo "unknown suite: $suite" >&2; exit 2 ;;
    esac
    [[ $suite != major ]] || continue
    echo "fetching $suite"
    # A subshell with its own `set -e`: calling it in an `if` would switch errexit off.
    set +e
    (set -e; "fetch_$suite")
    status=$?
    set -e
    if [[ $status -ne 0 ]]; then
        echo "FAILED: $suite" >&2
        failed+=("$suite")
        continue
    fi
    printf '  %s files, %s\n' "$(find "$corpus/$suite" -type f | wc -l)" "$(du -sh "$corpus/$suite" | cut -f1)"
done

link_major
du -sh "$corpus" 2>/dev/null || true
[[ ${#failed[@]} -eq 0 ]] || { echo "failed suites: ${failed[*]}" >&2; exit 1; }
