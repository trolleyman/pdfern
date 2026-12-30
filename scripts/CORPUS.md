# Test corpus

`scripts/fetch-corpus.py` downloads these into `corpus/` (gitignored). The script says which
commit of each.

| Suite | Source | Repository licence |
| --- | --- | --- |
| `pdfjs` | https://github.com/mozilla/pdf.js `test/pdfs/` | Apache-2.0 |
| `pdfbox` | https://github.com/apache/pdfbox (every `*.pdf` in the repo) | Apache-2.0 |
| `hayro` | https://github.com/LaurenzV/hayro (every `*.pdf` in the repo) | Apache-2.0 OR MIT |
| `pdfium` | https://pdfium.googlesource.com/pdfium `testing/resources/` | BSD-3-Clause and Apache-2.0 |
| `pptx`, `docx` | https://github.com/apache/poi `test-data/slideshow/` and `test-data/document/` | Apache-2.0 |
| `images` | https://github.com/image-rs/image `tests/images/` | Apache-2.0 OR MIT |

- `pptx` and `docx` also get the files in `crates/office/samples`, which were made for this.
- `corpus/major` holds links to a few substantial documents from these, for looking through by hand.
- These are the licences of the repositories. Many files were attached to bug reports by third
  parties, so the rights to an individual file may differ. Do not redistribute the corpus.
- Skipped: pdf.js `*.link` files (PDFs hosted elsewhere), PDFium `*.in` templates, and the PDFs that
  hayro's test manifests refer to but do not keep in the repository.
- The files are untrusted input, and some are deliberately malformed. Only parse them, through
  `pdfrond-bench corpus`, which runs each one in a child process with time and memory limits.
