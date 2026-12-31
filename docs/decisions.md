# Decisions

## What PDFrond is

The aim is that nobody has to go back to Acrobat, without what most people never use.

- **Everything happens on the computer of the user.** There are no accounts, no cloud and no AI, and nothing is collected.
- **The PDF library is our own**, not PDFium. So one library does everything, also on the web, and a wrong file can be handled the way we want.
- **GPUI draws the interface**, so that one source covers the desktop and the web. No Electron.
- **The models for text recognition are part of the app** rather than a separate download, as they are small.

Left out on purpose: measuring, what print shops need, 3D and video, portfolios, accounts, a cloud and AI.
Only if people ask: Bates numbering, PDF/A, comparing two PDFs, checking whether a certificate can be trusted, and locking files with one.

## How it looks

- Nothing that looks generated. No titles in capitals.
- Nothing moves while something loads, and choosing something moves nothing either.
- Text side by side shares a baseline.
- Soft shadows are good, subtle gradients are acceptable.
- Short, plain sentences in the interface, in British spelling. Three dots, not an ellipsis, and hyphens, not dashes.

## How it behaves

- **Tabs** are in the title bar, so they take no room from the page. One file has a tab too, so that nothing jumps when a second one comes. They only come
  back on the next start after a crash.
- **Ctrl+1 to 3 are for the zoom**, not for tabs.
- **Headers and footers are typed on the page**, with a tool like any other: its bar has what goes for all of them, and leaving it keeps what was
  typed. They stay settings with places for numbers and dates, not text of each page, so that one change goes for all pages. Those places show what
  they stand for on the page also while somebody types, on a tinted ground, and the cursor goes past each as if it was one character.
- **The watermark is a tool in the same way**, though nothing is typed on the page: its text is in the bar, or in a list of the bar if that is upright.
- **Text that was moved is marked in the content of the page**, with marked content that other programs ignore. Nothing else could tell later that it
  is not another line of the paragraph beside it.
- **The bookmark that the reader is at goes by its place, not by the order of the list**: the last one above a line a third down the view. One that was
  clicked counts until the pages move, as the last ones of a file can't get up to that line. Nothing unfolds by itself for it.
- **Printing is in the menu and on Ctrl+P**, not in the toolbar.
- **Undo and redo are on the right**, away from back and forward, as both pairs are arrows.
- **A press on a drawing with the tool for drawing goes on drawing**, rather than choosing it. Otherwise nobody could write over a stroke.
- **A shape has a fill or an outline**, as without both it could not be seen.
- **Highlights belong to what they are on**, and move and go with it.
- **Text added with "Fill & Sign" is only taken apart on a page where the tools for that are used**, as Acrobat no longer knows it as such afterwards.
- **Options at a side are the bar at the bottom turned upright**: the same buttons in the same order, one wide, with lists that open to the side.
- **New text is part of the page, and a text box is not**: that is the difference between the two tools.
- **A click takes the topmost thing that shows there**, and only where nothing does, one that is around it, such as a box without a filling.
- **Rings are the colours of an outline, and dots those of a fill**, instead of words for them.
- **The order of the sidebar tabs is fixed**, and none can be hidden.
- **Signing with a certificate has a panel of its own**, apart from drawn signatures, as it signs the whole file.
