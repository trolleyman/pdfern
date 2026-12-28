# pdfrond-office

Turns Word (`.docx`) and PowerPoint (`.pptx`) files into PDFs, for PDFrond. No other program is needed, and it also runs on the web.

The aim is that a document can be read, marked up and signed, not that it looks the same as in Microsoft Office to the last pixel.
Fonts that the computer lacks are replaced by similar ones.

| File | What |
| --- | --- |
| `package.rs` | The zip file, its parts, and how they refer to each other |
| `theme.rs` | The colours and fonts of a theme, which both formats share |
| `text.rs` | Laying out text and putting it on a page |
| `drawing.rs` | DrawingML: shapes, fills, lines and pictures, which both formats share |
| `docx.rs` | Word |
| `pptx.rs` | PowerPoint |
