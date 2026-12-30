# The plan

What comes next. What PDFrond can do is in [README.md](README.md), and how it is built and why in [docs](docs/README.md).
Finished things are ticked, and removed with the next release.

## For the release after v0.1.6

Built:

- [x] Bookmarks at the edge of the pages that they lead to, as a setting
- [x] Highlights and the like move with what they are on, and by themselves with the Move tool
- [x] Text from "Fill & Sign" of Acrobat can be moved, changed and deleted piece by piece
- [x] Undo while typing, a frame around text that is edited, and spelling and any colour there
- [x] Sidebar tabs with icons, the tools at a side, a colour taken from the page, and the icon while the web version loads
- [x] A bar for shapes with a row for the fill, one for the outline, and one button for the line
- [x] Brotli streams, and pages with many clips, gradients or groups several times faster
- [x] Documentation in `docs`
- [x] The scripts in Python, each run by uv with what it needs, and a test of the web version that checks things

In progress, asked for on 30 December 2026 after trying v0.1.6:

- [x] Buttons in a panel go on in a second row where there is no room, so that none is off its side
- [x] The bin does not cover the knob for turning, and beside the mouse there is a sign that it turns
- [x] Drawings: lines go along the edge of the page, the cursor shows where one can be held, and they can be turned
- [x] The symbol of a comment while it is written, and its bin beside the colours
- [x] The order of a text box can be changed while typing in it
- [x] Ends only for arrows, not for lines
- [x] The wheel over the zoom
- [x] A picture that was made larger than the page and smaller again is whole while it is dragged
- [x] Editing text of a page: the address on the first pages of "Free Culture", the knob for turning in the frame, and making the frame wider
- [x] Underlining and striking out tilted text of a page
- [x] Headers and footers on the page itself, as in Word: a double click there, text on the left, in the middle and on the right, and page numbers,
  dates and the name of the file put in. Anything else that can be on a page, too.
- [x] Select as the first tool and the usual one, and shorter names for the others
- [x] Other icons and a line in the menu for saving, and "Download" instead in a browser
- [x] The dot after the title stays where it is while the title is typed
- [x] Links to a page show which one at the bottom left
- [x] Undo right after each stroke of a drawing
- [x] Text that is moved close to other text stays apart from it, and what became one can be split again
- [x] Splitting a drawing into its strokes, and joining several into one
- [x] Smooth scrolling with a mouse wheel on the web in Linux
- [x] Files that are locked with a certificate
- [ ] Less memory for very large JPEG 2000 pictures. Begun: cutting the part in view out of the compressed data, so that only that is decoded, which
  also makes it sharp when zoomed in. The cutting works, but its pixels are not the same as those of the whole yet, and nothing uses it.
- [ ] One crate `pdfrond`, with signing and office files as features that are on unless switched off

## Which bookmark the reader is at

Planned on 30 December 2026, and not built yet.

- [ ] In the list of bookmarks, the one that the reader is at gets the look of the current page in the list of pages. That is the one whose place is
  the last at or above a line a third down the view, going by page and height, not by where it is in the list. So the order of the list
  does not matter.
- [ ] Of several with the same place, it is the innermost, such as a section that starts at the top of its chapter. One that leads nowhere, or to a
  website, never counts.
- [ ] If it is folded away, the closest bookmark around it that shows gets the look instead. Nothing unfolds by itself.
- [ ] A bookmark that was clicked stays the current one until somebody scrolls. The last sections of a document can't get up to that line.
- [ ] The list scrolls along to keep it in view, unless the mouse is over the list.

Not in the first version: a fainter look for those that were passed. In a list that is out of order they would be scattered over it, and "passed"
could mean above this place or really seen. If it is still missed after the rest is there: fainter text for those above this place, only
where the list is in order.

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

## The crates, and publishing them

To be agreed on before anything is renamed or published. Now there are:

| Crate | What it is | What it needs of the others |
| --- | --- | --- |
| `pdfrond-pdf` | Reads, draws, changes and writes PDFs. All others are around it. | nothing |
| `pdfrond-sign` | Makes and checks certificate signatures. Knows nothing about PDF. | nothing, only its tests use the PDF library |
| `pdfrond-office` | Word, PowerPoint and Markdown to PDF, and PDF to Word | the PDF library, but only in one file: `write_docx.rs`, for the paragraphs that it found |
| `pdfrond-app` | The app, whose program is called `pdfrond` | all three |
| `pdfrond-bench` | Compares and measures drawing | the PDF library |
| `pdfrond-wasm`, with `web` | The first web viewer, which the app replaced | the PDF library |

Proposed: **one crate for others to use, `pdfrond`**, which is `pdfrond-pdf` with a shorter name. What not everybody needs is behind features:

```toml
pdfrond = "0.2"                                       # Everything about PDFs
pdfrond = { version = "0.2", features = ["sign"] }    # And signing with a certificate, in one step
pdfrond = { version = "0.2", features = ["office"] }  # And opening Word, PowerPoint and Markdown files, and exporting to Word
```

- [ ] `pdfrond-sign` and `pdfrond-office` stay crates of their own below that, which `pdfrond` includes if asked. `office` brings about 90 more crates,
  so it should not come along unasked, and apart from each other they build side by side.
- [ ] A crate can not need one that needs it back. So `write_docx.rs` moves from `office` into `pdfrond`, behind its feature. After that,
  `office` only makes PDFs and needs nothing of ours.
- [ ] With the features come functions that join the parts, which the app does by hand now: `Document::open_any`, `Document::to_docx` and `Document::sign`
- [ ] `crates/wasm` and `web` go, as nothing uses them any more
- [ ] The app stays `pdfrond-app`. Its program can go on being called `pdfrond`.

Other ways to split it, and why not:

- All in one crate, with `sign` and `office` as folders in it: simpler to publish, but each change of the PDF part would build all of it again.
- The PDF library in smaller parts, such as reading, drawing and changing: they share most of what they are made of, and nobody asked for only one.
- A small `pdfrond` that only passes on `pdfrond-pdf` and the others: avoids moving `write_docx.rs`, but is one more crate and version to keep in step.

Before publishing, which can not be taken back (a name stays, and a version can only be marked as not to be used):

- [ ] Read through what is public. Some of it is only for the app, and should be hidden or named better.
- [ ] An example for each large part, a changelog, and version numbers that mean something. `cargo-semver-checks` finds changes that break others.
- [ ] Look once more at the licences of what is in `assets` and `third_party`, as those are in the package too
- [ ] Publish from GitHub, which needs no token ("trusted publishing"), first `pdfrond-sign` and `pdfrond-office`, then `pdfrond`

All of these names were free on 30 December 2026, and the PDF library packages at 750 KB. The app can not go there: its models for text recognition are
larger than the 10 MB that a crate can have, and our fixes in `vendor` would be left out. mise and the installers are for that.

## Ideas

Nice to have, none of them agreed on. The first three would help the most for the least work.

- **Lines to snap to** when something is moved: the edges and middles of what is around it, and equal distances
- **Highlights and comments as a list** to copy or save as Markdown, with their pages. Good for studying.
- **Dark pages**: the pages themselves in dark colours, not only the app
- **Two files side by side** in one window, or the same file at two places, perhaps scrolling together
- **Full screen** for reading and for presentations, with the arrow keys
- **Search in all open tabs**, and searching with patterns
- **A command line**: `pdfrond merge`, `split`, `compress`, `text` and `to-docx`, and the same for many files at once
- **Straighten scans**: turn them upright, cut off dark edges, and make the paper white
- **Tables to a spreadsheet**: copy a table so that it keeps its cells, or save it as CSV
- **Several pages on one sheet** when printing, and booklets
- **Fill in forms with what is known**: name, address and so on, kept only on the computer
- **Keys of one's own**, as a list in the settings
- **Say when there is a new version**, only if somebody turns it on, as it has to ask GitHub

## Later

A phone version may come.
