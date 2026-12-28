# Test corpus

`scripts/fetch-corpus.sh` downloads these into `corpus/` (gitignored). The commits are pinned in the
script; update both places together.

| Suite | Source | Commit | Repository licence |
| --- | --- | --- | --- |
| `pdfjs` | https://github.com/mozilla/pdf.js `test/pdfs/` | `94483ba72639bf578df3d76622cb664e035483d8` | Apache-2.0 |
| `pdfbox` | https://github.com/apache/pdfbox (every `*.pdf` in the repo) | `a4c0374c7d9d721c6199e612f765ea4965c00783` | Apache-2.0 |
| `hayro` | https://github.com/LaurenzV/hayro (every `*.pdf` in the repo) | `e189820e21fb499d20fd61977a6ed9099263a3cf` | Apache-2.0 OR MIT |
| `pdfium` | https://pdfium.googlesource.com/pdfium `testing/resources/` | `8d9f8aba18d48f3433103eae6851cde525821a26` | BSD-3-Clause and Apache-2.0 |

- `corpus/major` holds links to a few substantial documents from these, for looking through by hand.
- These are the licences of the repositories. Many PDFs were attached to bug reports by third
  parties, so the rights to an individual file may differ. Do not redistribute the corpus.
- Skipped: pdf.js `*.link` files (PDFs hosted elsewhere), PDFium `*.in` templates, and the PDFs that
  hayro's test manifests refer to but do not keep in the repository.
- The files are untrusted input, and some are deliberately malformed. Only parse them, through
  `pdfrond-bench corpus`, which runs each one in a child process with time and memory limits.
