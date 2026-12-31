# HexaPDF

Changes PDF files, on Windows, Android and in the browser. Files never leave the device.

## Pages
- Join PDF files and pictures (PNG, JPEG, WebP, BMP, GIF), and add empty pages.
- Turn, move, copy and delete pages. With the mouse, pages can be dragged to another place.
- Put page numbers on all pages or some, or words such as DRAFT across them, through which the page can still be read.
- Save some pages as a file of their own, or split a file into several.

## On a page
- Write text, draw by hand, highlight, draw boxes and ticks, and add pictures.
- Sign with the mouse, a pen or a finger. The signature is only remembered if you want that.
- Fill in forms: write into their fields, tick boxes and choose from lists. Tab goes to the next field, and in the saved
  file they can still be changed.
- Black out: when the file is saved, the page becomes a picture with the boxes painted into it. The text and
  pictures that were there are no longer in the file, and neither are its title and bookmarks.
- Everything can be moved, changed and undone until the file is closed.

The file that was opened stays as it is: saving asks for a new name first.

## Limits
- Text that is already in a PDF cannot be changed.
- Forms do not calculate, and passwords, buttons and signature fields of forms are left as they are.
- Text on a blacked out page can no longer be searched or copied.
- A digital signature in a file is no longer valid once the file is changed. Signing here puts a drawing on the page.
- Files with a password open with it, and are saved without one.
- Unsaved work is offered again after a crash, except from files with a password: nothing of those is stored.

## Tests
`cargo test`. To try real files: `HEXAPDF_FILES=list.txt cargo test --test real -- --ignored --nocapture`.

## Licence

HexaPDF is free and open source under the [BSD Zero Clause License](LICENSE): use it, change it, share it or sell it, for any
purpose. Naming the author is welcome, but not needed. Libraries and fonts by other people keep their own licences, which are
in [THIRD-PARTY.txt](THIRD-PARTY.txt); pass that file on with the app.
