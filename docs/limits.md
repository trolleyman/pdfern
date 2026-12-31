# Known limits

## PDF files

- Files that are locked with a certificate instead of a password open with a `.p12` or `.pfx` file with an RSA key. Certificates on cards or in the
  system can not be used, and the app can not lock files in this way.
- XFA forms, an older kind, can not be filled in.
- Of layers, what a file says about showing one only on screen or only in print is ignored. Printing shows what the screen does.
- Of very large JPEG 2000 pictures only the part in view is decoded, which takes up to 740 MB for the largest test file (`issue19517` of pdf.js,
  with 212 million pixels). Those that are stored in an unusual way are decoded as a whole, are less sharp when zoomed in far, and can take 2 GB.
- Selecting text that runs from right to left or from top to bottom does not work well, and right to left it can not be edited as part of a page.
- Redaction can not make some fonts anew, mostly those that forms are filled in with. The app says when that happens.
- A certificate signature is checked for changes since. Whether the certificate can be trusted is not checked, and the app says so.
- Scripts in forms run if they are the usual ones, such as sums and dates. Others do nothing.

Compared with hayro and Poppler, nearly all test files look the same. The rest differ mostly in sharpness or by a fraction of a pixel.
See [Testing](testing.md#comparing-with-other-renderers).

## Other files

- Markdown has no colours for code and no formulas. Pictures from the web are not fetched, and show as a link.
- Word and PowerPoint files become PDFs that look alike, not the same to the last line. There are no animations.

## The app

- New text on a page can only have Western European letters. With others, "Add or edit text" makes a text box.
- Text in a group that the page draws as one thing, which other programs often make, can be typed in but not turned by itself.
- Text that is part of a page can be moved and turned, but not made larger or smaller with "Select page content". Its size can be changed with the tool for
  editing text.
- While a line is dragged out, it shows without its ends and dashes.
- The app does not look for new versions.

## The web version

- It draws only with the fonts that it brings along, as browsers do not share theirs. Text boxes and forms show Western European letters, and
  East Asian text needs its font to be in the file.
- Characters that arrive very quickly over selected text can get lost, which was only seen with made-up input.
- There are no tabs, as the browser has its own.

## Not tried by a person

GitHub's machines build and start the app on Windows and macOS with each change, but this needs somebody who looks:

- Windows: the installer since it has a template of our own, scrolling with the wheel button, printing, snapping and resizing the window, spelling, and "Open with" for Markdown files
- macOS: a trackpad, printing, a Mac with a Touch Bar, and dragging a tab out of its window
- Linux: KDE, and printing on paper
- A touch screen on a phone. Text boxes and comments may not be possible to type in there.
- Saved files in Acrobat and Preview, for headers, watermarks, comments and forms on turned pages. Preview does not open files whose password has
  accented letters.
