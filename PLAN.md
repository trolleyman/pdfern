# The plan

What comes next. What PDFrond can do is in [README.md](README.md), and how it is built and why in [docs](docs/README.md).
Finished things are ticked, and removed with the next release.

## To be tried by a person

What only somebody at a computer can tell is listed under [known limits](docs/limits.md#not-tried-by-a-person). First of all Windows, where printing is
written but nobody has used it, and the crash on a Mac with a Touch Bar.

## From feedback

The numbers are only names for them. 12 and 13 come first, as updates need an installer that is known to work.

- [ ] **11. Updates.** A small file on trolleyman.org says which version is the newest, and the download comes from GitHub.
  - Windows: "Restart to update" downloads the installer, checks it, and runs it with `/P /R /NS`: only a progress bar, then the app again,
    and no new shortcuts. It closes the app without asking, so unsaved changes come first.
  - macOS, Linux and the portable version: at first only a message with a link. The `.deb` needs root, and the Mac app is not signed.
  - Updates are signed with a key of our own, which the app checks. A checksum from the same place would not help if that is broken into.
  - The website goes online before the release is published, so the file may only change when it is published.
  - Ask once whether to look for updates, and change [PRIVACY.md](PRIVACY.md), which promises no network use unless requested
- [ ] **12. Windows installer: no question about uninstalling** when there is an older version, as it installs over it. Written, in our own copy of the
  template of `cargo packager` (`crates/app/assets/windows/installer.nsi`), and it compiles, but nobody has tried it yet. A newer version goes straight to
  the progress bar. The first time there is one page before that, with the folder and "Install".
- [ ] **13. Windows installer: no desktop shortcut** unless it is ticked. In the same template, and to be tried with it.
- [x] **24. A handle for turning only where it works.** Text in a group that the page draws as one thing can not be turned by itself, so it has none.
  A line or area below the text no longer gets in the way of turning it.
- [x] **25. "Add or edit text" writes on the page itself**, and not a text box as the tool for those does. It can be typed in again, moved with "Select
  page content", and stays when saving without annotations.
- [x] **26. An icon of its own for "Select page content"**: a page with the arrow, as the dashed rectangle was for a tool that is gone.
- [x] **27. The icons of the sidebar tabs stay where they are** when another tab is chosen, with and without the name beside them.
- [x] **28. A click takes what one sees there**: round corners of a box count where they are drawn, and a text box only where its words are. Where nothing
  shows, it takes the topmost thing around, such as a box without a filling.
- [x] **29. Options of shapes**: the outline above the fill, as few empty places as possible, and round corners in a list with - and +.
- [x] **30. No buttons on the comment of a shape** or the like. They were for the shape, and deleting took all of it.
- [x] **31. Signatures and stamps that are pictures can be removed.** The question whether to do so was below the card and cut off.
- [x] **32. The signature and the stamp that were chosen last are chosen again** when their tool is opened, also after a restart. Images start with none.
- [x] **33. Signatures and stamps can be dragged into another order**, and the others move out of the way. They also close the gap after one is removed.
- [x] **34. The tool for stamps stays in use** after one was placed, for the next one. Signatures and images go back to "Select".
- [x] **35. Links have a slight fill** while their tool is in use, and the one under the mouse a stronger one with a thicker line.
- [x] **36. Redacting takes only what is below the area** from drawings and text boxes, as it does from the page. The rest of a stroke and the other words
  stay, and what was covered is really gone from the file.
- [x] **37. Crash while cropping** at a click near the top or bottom of a page. What is for headers there looked for its fields in the panel for cropping.
- [x] **38. After a crash, all files with unsaved changes open again.** The second one took the tab of the first, which was still opening and looked empty.
- [x] **39. "Reopen closed tab" as in Chrome**: off when there is nothing to reopen, and after a whole window was closed it brings back all of its tabs.
- [x] **40. The tool is called "Edit text"** again. It still adds text on empty places.
- [x] **41. Headers and footers like a normal tool**, in the `...` menu, rather than something of its own: any colour, the font size with - and +, the
  number and date themselves shown instead of what stands for them, and each part aligned while typing as it will be.
- [x] **42. The watermark as a normal tool too**, in the `...` menu, with the same options.
- [x] **43. "Open recent" in the File menu**, after "Open...", with the files that the start page lists. The menu bar of macOS has it already.
- [x] **44. An icon of its own for "Reopen closed tab"**, not the folder.
- [x] **45. Undo takes back the last area marked for redacting** while its tool is in use, before anything in the document, and redo marks it again.
- [x] **46. The Links tool says "Edit" before where a link goes**, as a click there edits it and does not follow it.
- [x] **47. Only the field in use shows a selection.** With Tab in the details of a document, all of the fields before kept theirs.
- [x] **48. The frame of a picture that was dragged off the page and back** is as large as the picture again, not only as the part that was in view.
- [x] **49. Several bookmarks can be selected**, with Ctrl and Shift as for pages.
- [x] **50. Delete removes the bookmarks that are selected.**
- [x] **51. "Copy path" above "Show in folder" in the File menu**, both apart from what saves.

## Signing and package managers

The rules and prices are those of 30 December 2026. Nothing is applied for or submitted yet. Releases have checksums and attestations, and mise installs
them. The project is three days old and has no stars, which rules out several of these for now.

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

## Publishing the library

`pdfrond` is one crate for others to use, with `sign` and `office` as features that are on by default. [Architecture](docs/architecture.md) says why these are
crates of their own below it. Nothing is on crates.io yet.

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
- **Bookmarks that were passed** in fainter text, only where the list is in the order of the pages. The one that the reader is at shows already.
- **Full screen** for reading and for presentations, with the arrow keys
- **Search in all open tabs**, and searching with patterns
- **A command line**: `pdfrond merge`, `split`, `compress`, `text` and `to-docx`, and the same for many files at once
- **Straighten scans**: turn them upright, cut off dark edges, and make the paper white
- **Tables to a spreadsheet**: copy a table so that it keeps its cells, or save it as CSV
- **Several pages on one sheet** when printing, and booklets
- **Fill in forms with what is known**: name, address and so on, kept only on the computer
- **Keys of one's own**, as a list in the settings

## Later

A phone version may come.
