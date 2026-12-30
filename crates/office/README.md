# pdfrond-office

Turns Word (`.docx`), PowerPoint (`.pptx`) and Markdown files into PDFs, as the feature `office` of [`pdfrond`](../pdfrond). No other program is needed, and it also runs on the web.

The aim is that a document can be read, marked up and signed, not that it looks the same as in Microsoft Office to the last pixel.
Fonts that the computer lacks are replaced by similar ones.

| File | What |
| --- | --- |
| `package.rs` | The zip file, its parts, and how they refer to each other |
| `theme.rs` | The colours and fonts of a theme, which both formats share |
| `text.rs` | Laying out text and putting it on a page |
| `lines.rs` | Paragraphs with indents, tab stops and pictures among the text |
| `table.rs` | Tables: how high rows are, borders, and splitting rows between pages |
| `numbering.rs` | Numbers and bullets of lists as text |
| `drawing.rs` | DrawingML: shapes, fills, lines and pictures, which both formats share |
| `metafile.rs` | WMF and EMF pictures as drawings, and BMP |
| `chart.rs` | Charts, from the values that the file keeps next to them |
| `locked.rs` | Files with a password |
| `docx.rs` | Word: reads the styles, lists, text, tables and drawings into pieces, and puts these on pages |
| `markdown.rs` | Markdown, by way of what `docx.rs` reads. Pictures come from beside the file, and are never fetched. |
| `pptx.rs` | PowerPoint: slides with what they take from their layouts and masters, the text in shapes, and tables |
