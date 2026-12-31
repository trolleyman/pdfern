# The plan

What comes next. What PDFrond can do is in [README.md](README.md), and how it is built and why in [docs](docs/README.md).
Finished things are ticked, and removed with the next release.

## To be tried by a person

What only somebody at a computer can tell is listed under [known limits](docs/limits.md#not-tried-by-a-person). First of all Windows, where printing is
written but nobody has used it, and the crash on a Mac with a Touch Bar.

## From feedback

The numbers are only names for them. What is left, in this order: 12 and 13 on Windows, then 11. A release fits after 12 and 13.

- [x] **1. Opacity of a fill.** The picker shows it, but `set_color` drops it. A shape has only one opacity now, so the fill needs one of its own, which
  is kept in the file and read back. That of the outline stays separate.
- [x] **2. Thickness as `- 2 +` everywhere**, as the highlighter has it. The pen has only that. Shapes have a list for the line style before it, with
  dashes and the ends of arrows, and no thicknesses in it.
- [x] **3. "Put on every page"** becomes "Repeat on all pages...". It is in [using.md](docs/using.md) too.
- [x] **4. Hands as cursors**: a closed one while dragging pages or bookmarks in the sidebar, the frame for cropping, or something of a header or
  footer. Over pages and bookmarks it stays the normal pointer.
- [x] **5. Rotating**: two arrows in a circle on the handle itself, an open hand over it and a closed one while turning. The badge at the mouse goes.
- [x] **6. Resizing a text box is slow.** What is dragged follows the mouse once a frame, not with each of up to 1000 events a second, and only the
  fonts that a box has are loaded. That is a tenth of the work. It could not be made to lag in a test here, so whoever found it slow should try again.
- [x] **7. Eraser**: a click deletes the whole stroke, not the whole drawing, and dragging rubs out bit by bit. The stroke under the mouse is
  highlighted, so that one sees what a click takes.
- [x] **8. Signatures, stamps and images in the same kind of menu**: a list, level for the tools at the bottom and upright at the sides, with a `+` at
  the end to draw, make or open one. What is chosen follows the mouse, faintly, and a click places it. Images list the last ones by their
  paths, without those that are gone. With none, the button opens a file.
- [x] **9. Options beside the tools when those are at the left or right**: the same bar as at the bottom, from top to bottom and one button wide. The
  fonts, the style of a line and its ends each have a button with a list, and shapes have a column for the fill and one for the outline. The colours of an outline are rings and those of a fill dots,
  at the bottom too. In a very narrow window, and for forms, links and redacting, they stay at the bottom.
- [x] **10. Cursors that say what a click does.** Small pictures beside the cursor, as GPUI only has those of the system: a chain for a new link, the
  comment where it will be, a black box for redacting, a dropper with the colour below it, a "T" for a text box, and a dot as thick as the
  pen or highlighter. Cursors of our own need changes to GPUI for each system, only if the pictures lag too much.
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
- [x] **14. Tabs of the sidebar**: the open one with its icon and name, the others as icons, and all of them if there is room. If not, first the name
  goes, then the last ones go into `...`, but never the open one. The sidebar starts about 260 wide rather than 200, so that names fit.
- [x] **15. Two tools to select rather than three.** "Select" is for text and what was added, and dragging from an empty place makes a rectangle. With
  Ctrl it does so over text too. "Move" is "Select page content" now, which also takes what is part of the page, by a click, with a rectangle or
  one by one with Shift. "Rectangle select" and "Include page content" are gone.
- [x] **16. Show in folder** in the File menu: "Show in Explorer" on Windows, "Show in Finder" on macOS and "Show in folder" on Linux. The menu of a tab
  had it and "Copy path" already, but by the same name everywhere, and the name of the file covered its first lines.
- [x] **17. Colours and options of tools are remembered** by the program, for all documents and after a restart: colour, opacity, thickness, font and the
  custom colour of each tool. The pen and text boxes start blue. What is changed on the page without its tool leaves the tool alone.
- [x] **18. Highlighted words disappeared while a text box was chosen**, as what was added after the box was drawn once more on top of the page, where a
  highlight has nothing to tint. Only what overlaps the box is drawn again now, and no highlights. Marks on a box that is emptied stay too.
- [x] **19. The highlighter only marks text.** Between lines or just beside text it takes the nearest, rather than starting a stroke. Drawing freely is
  "Freehand" in its bar, off at first, and always on for pages without text.
- [x] **20. Double click and drag marks whole words**, also from between two lines, and for selecting too. Spaces around them are left out.
- [x] **21. Adding text without a box first.** "Edit text" is "Add or edit text" now, and a click with it on an empty place starts typing there. Close to
  a line that is there nothing happens, as that was only missed by a little.
- [x] **22. Scrolling with the wheel button.** After a click, the pages scroll the faster the further the mouse is from there, until another click, the
  wheel or Esc. Holding the button works too. It is our own on all systems, with a setting that is only on by default on Windows.
- [x] **23. The sidebar chooses its columns** by its width, one for each 150 pixels, and pages still grow to fill it. The slider, its setting, and
  Ctrl with the wheel are gone. It can be up to 900 wide, and at most half of the window.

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
