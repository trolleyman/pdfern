#!/usr/bin/env bash
# Download the public PDF test corpus into corpus/<suite>/.
#
# usage: scripts/fetch-corpus.sh [suite...]     (default: all suites)
#        scripts/fetch-corpus.sh major          (only make the links in corpus/major again)
#   WORK=<dir>   where to put clones/archives (default: a fresh mktemp dir, removed on exit)
#
# Sources and licences are listed in scripts/CORPUS.md. The files are untrusted: this only copies
# regular *.pdf files out of the pinned commits and never runs anything from those repos.
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
corpus=$root/corpus

PDFJS_COMMIT=94483ba72639bf578df3d76622cb664e035483d8
PDFBOX_COMMIT=a4c0374c7d9d721c6199e612f765ea4965c00783
HAYRO_COMMIT=e189820e21fb499d20fd61977a6ed9099263a3cf
PDFIUM_COMMIT=8d9f8aba18d48f3433103eae6851cde525821a26

if [[ -n ${WORK:-} ]]; then
    mkdir -p "$WORK"
    WORK=$(cd "$WORK" && pwd)
else
    WORK=$(mktemp -d)
    trap 'rm -rf "$WORK"' EXIT
fi

# checkout <suite> <url> <commit>: shallow blobless clone holding only the *.pdf files.
checkout() {
    local dir=$WORK/$1
    if [[ ! -d $dir/.git ]]; then
        git init -q "$dir"
        git -C "$dir" remote add origin "$2"
    fi
    git -C "$dir" config core.symlinks false
    git -C "$dir" sparse-checkout set --no-cone '*.pdf' '*.PDF'
    git -C "$dir" fetch -q --depth 1 --filter=blob:none origin "$3"
    git -C "$dir" -c advice.detachedHead=false checkout -q --force "$3"
}

# install_pdfs <suite> <source dir>: replace corpus/<suite> with the PDFs under the source dir.
install_pdfs() {
    local dest=$corpus/$1 src=$2 rel
    rm -rf "$dest.new"
    mkdir -p "$dest.new"
    while IFS= read -r -d '' rel; do
        # In steps that macOS knows too.
        mkdir -p "$(dirname "$dest.new/$rel")"
        install -m 0644 "$src/$rel" "$dest.new/$rel"
    done < <(cd "$src" && find . -name .git -prune -o -type f -iname '*.pdf' -size +0 -print0)
    rm -rf "$dest"
    mv "$dest.new" "$dest"
}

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

# Links to a few substantial documents, for looking through by hand. The comparison skips links, so they do not count twice.
link_major() {
    local name file missing=0
    rm -rf "$corpus/major"
    mkdir -p "$corpus/major"
    while read -r name file; do
        if [[ -f $corpus/$file ]]; then
            ln -s "../$file" "$corpus/major/$name.pdf"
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
END
    printf '  major: %s links' "$(find "$corpus/major" -type l | wc -l)"
    if [[ $missing -gt 0 ]]; then printf ', %s left out because their suite is not there' "$missing"; fi
    echo
}

suites=("$@")
[[ ${#suites[@]} -gt 0 ]] || suites=(pdfjs pdfbox hayro pdfium)

failed=()
for suite in "${suites[@]}"; do
    case $suite in
        pdfjs|pdfbox|hayro|pdfium|major) ;;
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
