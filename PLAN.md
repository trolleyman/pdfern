# The plan

What comes next. What PDFrond can do is in [README.md](README.md), and how it is built and why in [docs](docs/README.md).
Finished things are ticked, and removed with the next release.

## For the release after v0.1.6

All built:

- [x] Bookmarks at the edge of the pages that they lead to, as a setting
- [x] Highlights and the like move with what they are on, and by themselves with the Move tool
- [x] Text from "Fill & Sign" of Acrobat can be moved, changed and deleted piece by piece
- [x] Undo while typing, a frame around text that is edited, and spelling and any colour there
- [x] Sidebar tabs with icons, the tools at a side, a colour taken from the page, and the icon while the web version loads
- [x] A bar for shapes with a row for the fill, one for the outline, and one button for the line
- [x] Brotli streams, and pages with many clips, gradients or groups several times faster
- [x] Documentation in `docs`

## To be tried by a person

What only somebody at a computer can tell is listed under [known limits](docs/limits.md#not-tried-by-a-person). First of all Windows, where printing is
written but nobody has used it, and the crash on a Mac with a Touch Bar.

## Signing and package managers

The rules and prices are those of 30 December 2026. Nothing is applied for or submitted yet. Releases have checksums and attestations, and mise installs
them. The project is three days
old and has no stars, which rules out several of these for now.

What to pay for, so that systems do not warn:

- [ ] **macOS: the Apple Developer Program, 99 USD a year.** The warning goes away for everybody at once, and Homebrew needs it too. Callum makes the
  account, a "Developer ID Application" certificate and a key for notarising. Those go in the secrets of the repository, and `cargo packager`
  signs and notarises with them.
- [ ] **Windows**, any one of these. None removes the warning of SmartScreen at once, not even the expensive EV certificates any more. It goes
  once enough people have downloaded the app, but with a signature that carries over to the next version, and the name of the publisher shows.
  - Artifact Signing of Microsoft: 9.99 USD a month, and made for GitHub Actions. For people only in the US and Canada, and for companies also in
    the EU, the UK and some other countries.
  - Otherwise a certificate for a person, whose key is in the cloud: about 209 EUR a year at Certum, or 129 USD at SSL.com and from 20 USD a month
    for signing. To ask before buying: whether it signs on GitHub without somebody typing a code.
  - The cheaper one of Certum for open source, about 50 EUR. The same question goes for that.
  - SignPath is free, but only for what has "a certain verifiable reputation", so it will likely refuse for now. It also wants a section "Code
    signing policy" in the README and on the releases, with who reviews and approves. The privacy statement that it asks for is `PRIVACY.md`.
  - The Microsoft Store: it signs by itself, and there is no warning at all. Needs a package in another format (MSIX), and Callum's account.
- [ ] **Linux: nothing to pay.** Packages are not signed one by one. Only a list of our own for `apt` would need a key (GPG), whose private half would be
  a secret of the repository. It is the way to get updates on Debian and Ubuntu.

Recommended: Apple first, as it helps the most. For Windows the Store, as it is the only way without a warning, and beside it a certificate for the
installer on GitHub.

Package managers that nothing stands in the way of:

- [ ] winget (Windows). It takes installers that are not signed if they install silently and pass its virus scans, and has no rule about how
  known an app is. Callum has to agree to Microsoft's contributor licence and open the pull request. Files can be prepared here.
- [ ] AUR (Arch Linux), as `pdfrond-bin`, made of the `.tar.gz`. Needs an account there with an SSH key, which is Callum's.

Once the app is better known:

- [ ] Homebrew (macOS): signed and notarised, a repository of at least 30 days, and 225 stars, 90 forks or 90 watchers if we submit it
  ourselves (a third of that if somebody else does). A list of our own (a "tap") is possible before that, but does not remove the warning.
- [ ] Scoop (Windows), in its list "Extras": 100 stars or 50 forks. It would use the portable version.
- [ ] Flathub (Linux): not for apps that have "only existed for a very short period". Everything is built from source without a network.
  **Its files must not be written with AI, nor the pull request and the replies in it, so Callum has to do that alone.** How much of the
  app was written with AI has to be said, and they may refuse it for that. The ID would be `org.trolleyman.pdfrond`.

After that, a release can update winget and the AUR by itself, with a token for each on GitHub. The app does not look for updates, so
package managers are how people get new versions.

Rules: [mise](https://mise.jdx.dev/dev-tools/backends/github.html), [SmartScreen](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/smartscreen-reputation),
[Artifact Signing](https://learn.microsoft.com/en-us/azure/artifact-signing/quickstart), [SignPath](https://signpath.org/terms), [winget](https://github.com/microsoft/winget-pkgs/blob/master/doc/Validation.md),
[AUR](https://wiki.archlinux.org/title/AUR_submission_guidelines), [Homebrew](https://docs.brew.sh/Package-Acceptance-Policy),
[its apps](https://docs.brew.sh/Acceptable-Casks), [Scoop](https://github.com/ScoopInstaller/Extras),
[Flathub](https://docs.flathub.org/docs/for-app-authors/requirements).

## Publishing to crates.io

Not agreed on yet. The names `pdfrond`, `pdfrond-pdf`, `pdfrond-sign` and `pdfrond-office` were free on 30 December 2026. A name can not be given back, and
a version can not be deleted, only marked as not to be used.

- [ ] `pdfrond-pdf` is the one that others could use: a library that draws and changes PDFs, all in Rust. It packages as it is, at 750 KB.
  Before that: read through what is public and make private what is only for the app, an example for each large part, a changelog, and a check of
  the licences of what is in `assets` and `third_party`.
- [ ] `pdfrond-sign` packages as well (19 KB). `pdfrond-office` needs a version beside the path of `pdfrond-pdf`.
- [ ] The app can not go there as it is: its models for text recognition are larger than the 10 MB that a crate can have, and the two crates in `vendor`
  with our fixes would be left out. `cargo install` would need both solved. mise and the installers do that job already.
- [ ] The versions: the libraries say 0.1.0 and never changed. Once published, each change of what is public needs a new one. `cargo-semver-checks` finds
  those, and publishing from GitHub needs no token ("trusted publishing").

Proposed: only `pdfrond-pdf` and `pdfrond-sign`, once what is public has been tidied.

## One language for the scripts

Not agreed on yet. `scripts` has shell, Python, Swift and JavaScript for Node. Proposed: Python with [uv](https://docs.astral.sh/uv/guides/scripts/), where a comment at the
top of each script names the version and packages that it needs, and `uv run` or `./script.py` gets them. Most of it is Python already, and the shell
ones only start other programs, which `subprocess` does as well. Bun Shell would be shorter for those, but be one more language beside the Python that has to stay.

- [ ] `bench-desktop.sh`: small, and can use `desktop.py`
- [ ] `build-web-app.sh`: runs in the release too, which then needs uv there (`astral-sh/setup-uv`)
- [ ] `fetch-corpus.sh`: the longest one. Its commits and `CORPUS.md` say the same and could come from one list.
- [ ] `test-ui.cjs`: with Playwright for Python, and real checks instead of only screenshots. Then GitHub can run it.
- [ ] `test-desktop.py` and `desktop.py` need `gi` of the system, which uv can not install well. They stay with the Python of the system.
- [ ] `test-macos.swift` stays, as it talks to macOS itself.
- [ ] `licences.py`: only the comment at the top

To decide on the way: whether `crates/wasm` and `web`, the earlier viewer with a build script of its own, are still worth keeping.

## Later

A phone version may come.
