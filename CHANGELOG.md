# Changelog

All notable changes to sealwax are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Convert static HTML with print CSS using `sealwax.html_to_pdf` in Python and
  `sealwax_html::html_to_pdf` in Rust. Umbruch 0.9.3 lays out the pages.
  Sealwax writes searchable text, vector graphics, embedded images, bookmarks and links,
  and reports missing glyphs and omitted items.

## [0.16.0] - 2026-12-22

### Added

- Saving with the encryption the document came with: `SaveOptions::keep_encryption`,
  `save({ encryption: "keep" })` in JavaScript, `save(encryption="keep")` in Python. The method, the
  passwords and what the issuer allows stay, so that a form that may be filled and not modified
  stays so once filled. A document that asks for a password to open, or whose strings and streams
  are not all encrypted alike, is refused with an error of its own (`Error::EncryptionNotKept`,
  `PdfEncryptionNotKeptError`). Without the option nothing changes: the document is saved without
  encryption.

### Fixed

- A document encrypted, written with a cross-reference stream and whose `startxref` is wrong opened
  as one that is not encrypted: `refuse_encrypted` let it through, and its metadata said nothing of
  the encryption. A document to repair also keeps its information and its identifier when it is
  saved, as one with a table does, and when a trailer that names no catalog follows the one that
  does (a linearized file). An encrypted document whose trailer nests deeper than 256 levels is
  refused.

## [0.15.0] - 2026-12-09

### Fixed

- Redaction left text under an area when it was in the group of a soft mask (`/SMask` of a graphics
  state), which shows through all that is painted with it, and Type 3 glyphs higher than the size of
  their font, as scanners and Ghostscript write them: those are now where their procedure draws. A
  shape of a soft mask is cut around the areas, and what it shows elsewhere stays. Pages with such
  content are worth redacting again.
- Redaction placed some glyphs elsewhere than hayro draws them, and took out a neighbour or left
  one under the area: vertical text stretched by `Tz`, operators given more operands than they
  take, Type 3 glyphs drawn with the line around them, and fonts that are not embedded and narrower
  than the font drawn in their place.
- Redaction took out a path when the last point it moved to, which draws nothing, was under an
  area.
- Redacting all the glyphs of text that clips (`Tr` 4 to 7) showed whole what was painted through
  it: it now shows nothing, as before.
- Redaction took out of the resources of a page a name that a Type 3 glyph or a pattern drawn on it
  borrows, when the page used it too: the glyph lost its graphics state, or its image (0.14.1 too).
- Redacting text shown by `"` wrote its spacing with four decimals, and text of almost no size
  whose size a graphics state, or the content drawing a form, had set lost its spacing: the text
  after the area moved. The second still moves when the resources give its font no name.
- `glyphs` left out text stroked right after text filled in a form, and placed about an em off the
  vertical glyphs of a font that a form also writes horizontally.
- Redaction left in the page what an area covers when it has no surface, such as text or an image a
  matrix flattens, or a path of no height. Lines are now measured as they are drawn: a width set by
  a graphics state (`/LW`) was ignored, and so were a matrix that stretches the line one way, the
  point two lines make, square ends, and the line drawn around text (`Tr`).
- Redaction left a shape painted with a tiling pattern when its colour space was set again after the
  pattern.
- `rebuilt_for_redaction` keeps the fonts, colour spaces, graphics states, property lists, forms and
  images that contents name, and no other. Copies made before are worth making again.
- A page kept its size and lost the resources it inherits once saved, copied, merged or converted
  to PDF/A when it names no `/Parent`, one that does not exist, one outside the page tree or an
  object that is no node, or when the node above it is written in the `/Kids` of another: what it
  inherits comes from the node that lists it, as hayro reads it (0.14.1 too).
- Resources written in the page tree, and inherited by several pages, are written once when the
  document is saved or its pages are copied. Each page had its own: a file of 233 KB became one of
  8.9 MB, and is now one of 32 KB.
- The pages written in the page tree itself, and not as objects of their own, can be modified and
  saved: each took the place of the object around it, and the document could not be saved. An
  incremental save of such a document, once modified, is refused (`Unsupported`).
- The deadline is looked at while a page is read, and not only between pages: 16 seconds past it
  for a small file of nested forms. A page is not rendered when the time left is too short for it.
  In a browser it is still looked at between pages only.
- Small files that took gigabytes or minutes are refused (`LimitExceeded`): page trees read again
  and again (`page tree`), the object streams of encrypted documents, JBIG2 images made of many
  regions (`max_image_pixels`), an image drawn many times, the colour spaces and layers hayro reads
  again each time something is drawn, a font too long for hayro to keep set again and again
  (`max_page_cost`), and contents read again for each page to make a redacted copy (`contents`).
  The 10,000 pages of a document that FPDF writes, sharing resources that name an image for each,
  still open, and a tall scan coded with MMR still renders.
- Rendering a dashed line of a few bytes took gigabytes: the renderer cuts all of it into dashes,
  on the page or off it, and holds them all. The dashes count for `max_render_bytes` and
  `max_page_cost`. A dash of negative length, which made rendering run forever (0.14.1 too), is
  refused (`Unsupported`).
- A JPEG 2000 image of 255 colours and an opacity is refused (`image components`): it made hayro
  panic, which ends the program in a browser.
- A damaged file with an attached text of long lines full of percentages opens again, up to lines
  almost three times as long: 0.14.1 refused it (`objects in objects`).

### Changed

- Redacting a page fails (`Malformed`, `Unsupported`) when the group of a soft mask it sets cannot
  be read, as for a form, even when nothing is painted through it.
- `rebuilt_for_redaction` fails (`Unsupported`) when a content cannot be decoded and its resources
  name what no other content draws: what was redacted could not be told from what is still drawn,
  and came along. Of 1,123 documents, one is refused, made by a fuzzer.
- A redacted copy of a document of many photos without a lossy compression is made twice as fast.
- Opening a document goes down its whole page tree, as hayro does: 170 ms more for 200,000 pages.

## [0.14.1] - 2026-12-08

### Fixed

- `rebuilt_for_redaction` left redacted content in the file when the resources of a page still named
  it: those of another page sharing them, as pages often do, or a second name of the same form or
  image. Nothing drew it, and it could be taken out of the file. The forms, images and tiling
  patterns no page draws now stay behind, alternate images included. So do the private data of
  applications (`/PieceInfo`), the metadata, the attached files (`/AF`, `/MCAF`), `/OPI` and `/Ref`
  of what the pages draw: only those of the page did, and a form could keep its text as it was in
  its own. Copies made before are worth making again. What still comes along is all that the
  resources name when a content cannot be decoded, the images of the glyphs of a Type 3 font still
  in use, the files attached to annotations left visible, and the rest of the property lists, whose
  `/ActualText` and `/Alt` are text.
- Small files that made hayro run for minutes, whatever the deadline, or abort the process, are
  refused (`LimitExceeded`): images written in the content whose end takes too long to find
  (`inline images`), forms, patterns and glyphs drawing one another more than 100 deep
  (`forms in forms`), a fax image whose parameters give it more than `max_image_pixels`, whatever
  its dictionary declares.
- Reading a content counts for `max_page_cost`, one for 64 bytes, each time it is drawn: 50 KB of a
  nearly empty form drawn many times took minutes. So do the annotations, and the fonts, colour
  spaces, shadings, patterns, graphics states, forms and images a content names, each time it does:
  hayro reads them again, and decodes again the meshes and the functions of graphics states.
- The glyphs of a Type 3 font count for `max_page_cost` when a form shows them in the font of what
  draws it, or when the font comes back with a saved state, and an appearance without resources
  counts with those of its page. A page that uses such a font and saves more than 60,000 states one
  in another, its forms included, is refused (`saved states`): hayro no longer restores the font.
- `max_stream_bytes` counts all hayro decodes to open a document: object streams without their
  type, with an escaped one or after a long dictionary were not found, and 600 KB took 1 GB. An
  object stream whose filters are in another object is refused, as are their parameters unless
  `FlateDecode` is the only one. So are a cross-reference or object streams naming more than
  8,388,608 objects (`cross-reference entries`, `objects in object streams`), an object stream of
  more than 1 MB that cannot be read, which hayro decodes again for each object (`object streams
  that cannot be read`), a file whose trailers would make hayro read more than 2 GB to repair it
  (`trailers`), and one whose objects, written one in another, would make it read the file many
  times over (`objects in objects`). What repairing a file would take only counts when its
  cross-reference is wrong. The object streams of an encrypted document are still not counted, and
  nothing is when `max_stream_bytes` is unbounded.
- `max_stream_bytes` counts the streams of a page's content together, as they are joined, and the
  colour profiles, palettes, functions, transfer functions, font programs and character maps, and
  JBIG2 symbols the page uses. Filters, their parameters and the sides of an image are read as
  hayro reads them when they are given twice.
- `max_render_bytes` bounds what decoding an image takes to extract it or to redact a part of it: a
  pixel may have 32 colours, and 1 KB took 8 GB. Past it, `extract_image` fails and a redaction
  takes the image out whole. Of 2,245 documents, one has such an image, a JPEG 2000 of 212 million
  pixels that took 8.5 GB: raise the bound to extract it. The entries of an image are read by their
  short names first, as hayro reads them.
- The font and the dashes a graphics state sets count for `max_page_cost` and `min_dash_period`, as
  do those set by `Tf` and `d` after an extra operand.

## [0.14.0] - 2026-12-08

### Changed

- Documents are read and rendered with hayro 0.10 (0.9 before). Over the 1,123 documents of the
  pdf.js test corpus, pages render about 15 % faster and their text is read about 7 % faster;
  text that had no Unicode value is now read in over a dozen of them, mostly in composite fonts;
  gradients, meshes, JPEG 2000 colours and the colours of Type 3 glyphs are drawn closer to what
  the file says.
- A document encrypted with an empty user password, which opens without one, opens with any
  password: a wrong one was refused (`PasswordRequired`) before. One that needs a password still
  refuses a wrong one.
- The content of a page is read past a stray `)`, `{`, `}` or `>`, where reading stopped: what
  follows is now drawn, extracted and redacted. An image written in the content without its `EI`
  ends it. Annotations that follow an entry of `/Annots` that is no dictionary are drawn.
- Redaction refuses content that saves more than 65,000 graphics states one in another
  (`LimitExceeded`), hayro not restoring those past 65,535, and content with an image without its
  `EI` (`Malformed`), what follows being drawn or not depending on the reader.

### Fixed

- A document encrypted with RC4 or AES-128 opens with its owner password; only its user password
  opened it before.
- A page whose dictionary holds a stray `)` is read; the document was refused as missing a page.
- Redaction left text under an area in content that is damaged or unusual: an operator with more
  operands than it takes (`0 1 0 0 1 120 90 Tm`), one glued to a point (`.Q`), a malformed number,
  an operator written with escapes, a text matrix restored by `Q`, a form that shows text in the
  text object drawing it, an image written in the content with `EI` in its data. Operands and
  images are now read by hayro itself, so that text is looked for where it is drawn.
- Redacting a form without resources of its own left the form as it was before in the file, and
  the images blanked on the page: its copy was given the resources of the page, which named them.
- `/ActualText`, `/Alt` and `/E` written after an extra operand of their `BDC` go with the content
  redacted.
- A deadline stops a redaction while it reads and copies forms.
- `max_stream_bytes` counts damaged data as hayro decodes it: deflated data whose zlib header
  declares too large a window, that copies from before its start, or that another filter reads
  after the damage; `z` inside a group of ASCII85. Such data counted for nothing, or up to the
  damage, and was then decoded whole. It also counts the streams of `/Contents` that follow an
  entry that is no stream.
- A JPEG 2000 or JBIG2 image behind a filter with a predictor is refused (`max_stream_bytes`): its
  size could not be read, and it was decoded whatever it was.

## [0.13.0] - 2026-12-06

### Added

- `Document::field_nodes` (Rust): every field of the form's field tree, terminal or not, with
  its full name and its widgets, from the walk the census and `signature_fields` read.
  `Document::inherited_entry` and `Document::field_full_name` (Rust): what a field hands down and
  its full name, read from a widget up its `/Parent` chain. Creating a field, making a template,
  signing, reading the fields of the pages and the PDF/A conversion read the field tree through
  them, and no longer each walk it their own way.
- `Document::field_name_taken` (Rust): whether a name is taken, by a field of the field tree or
  by the field of a widget on a page, or has fields under it. Creating a field and signing both
  read it.
- `SignatureField::widgets` (Rust): the kids of a signature field that are widgets, the ones
  `remove_signatures` and `clear_template` take out with its signature.
- `Limits::max_render_bytes` (`max_render_bytes` in Python, `maxRenderBytes` in WebAssembly;
  1 GiB by default): what the renderer may hold to draw a page, besides its image. It keeps the
  pixels of every image and pattern a page draws until the page is done; they are now added up
  before anything is drawn, and a page past the bound is refused (`LimitExceeded`) by `render`,
  `render_png` and `grayscale`. A page refused can be drawn at a lower scale, or with a higher
  bound.

### Changed

- `add_field` and the PDF/A conversion refuse a form whose field tree is deeper than 32 levels,
  of more than 100,000 nodes, or whose full names take more than 16 MiB (`LimitExceeded`),
  before anything changes, as signing and `clear_template` already did; they read part of it
  before. Signing refuses such a form with `field_tree` or `field_names` (it said `signature
  field tree`), and a kid listed many times under one field is read once.
- Signing refuses a field name a widget on a page takes, or that a field's name continues with
  a period (`FieldExists`), as creating a field already did; it looked at the field tree's names
  alone.
- A widget's field is read at most 33 parents up its `/Parent` chain (64 before): from a widget
  under a field 32 levels down, as deep as the field tree is walked.
- `clear_template` counts a field that has no name, of its own or above it, among the fields it
  clears, as the census counts it.

### Fixed

- A field with neither a name (`/T`) nor a type (`/FT`) of its own but with kids is read as the
  field it is, not as a widget: the fields under it are counted by `metadata()` and the census,
  listed by `signature_fields`, verified, and kept out of a name already taken. They were left
  out before.
- `max_image_pixels` bounds a JPEG 2000 or JBIG2 image at the size its own data give it, which is
  the size it is decoded to, before rendering, `extract_image` or a redaction decode it; the size
  its dictionary declares was the only one read before. An image's `/Mask` is bounded as its
  `/SMask` is.
- `max_stream_bytes` counts every image written in a page's content; it stopped at the first one
  it had to decode.
- Rendering counts each copy of a pattern's cell it draws towards `max_page_cost`, as the bound
  says; it counted the cell once.
- `sealwax-compose` and `sealwax-convert` are published with their licence files.

## [0.12.0] - 2026-12-05

### Added

- `Document::untie_removed_annotations` (`untie_removed_annotations` in Python,
  `untieRemovedAnnotations` in WebAssembly): what ties a tagged document's structure tree to
  annotations no page lists any more goes, for a caller that took annotations out by other means.
- `Document::signature_fields` (Rust): the form's signature fields, each with the signature it
  holds, its own value or the one a parent hands down to it. It is the one rule sealwax reads
  wherever a signature field counts as signed.
- `Document::remove_form` and `Document::remove_validation_data` (Rust): the form taken out of
  the catalog with the signature permissions (`/Perms`) and the validation data (`/DSS`), and the
  validation data alone. Flattening, `clear_flattened_form` and `remove_signatures` call them.

### Changed

- `metadata()` and `census()` count the form's fields on the document as it stands, changes made
  to it included: after `remove_signatures`, `signed_signature_fields` no longer counts what was
  taken out. What they cannot read is left out, the rest still counted, past the deadline too.
  `optimize` reads the signature fields directly, so a form it cannot read stops it.
- `verify_signatures` lists one check a signed field. A signature a parent holds for kids with
  names of their own is listed under each kid's full name, as `metadata()` already counted them
  (it was listed once, under the parent's name), and checked once. `add_validation_data` names
  such a field by its full name.
- The field tree is read 32 levels deep, each object once: a deeper signature field refuses
  verifying and signing (`LimitExceeded`) rather than going unseen.
- When flattening, taking a form's annotations out, `clear_flattened_form` or `clear_template`
  take signature data out (a signed field, a certification's lock, or validation data),
  `save_incremental` is refused afterwards, as after `remove_signatures`: the bytes the document
  was opened from still hold it. A form nobody signed, usage rights alone (`/UR3`) included, can
  still be saved incrementally.

### Fixed

- Flattening a signed document (`flatten`, `flatten_fields`, `apply_xfdf` with `flatten` or
  `remove_annotations`, `apply_redactions`) took its form and signature permissions out but kept
  its validation data (`/DSS`): the signers' certificates, OCSP responses and CRLs. It goes now
  too, and `clear_flattened_form`, which kept both, takes `/Perms` and `/DSS` out as well (its
  `/DocMDP` kept the signature itself in the saved file). A usage rights signature (`/UR3`) goes
  with the form it grants rights over; `remove_signatures`, which keeps the form, keeps it. The
  signature dictionaries the fields held are written over with null, for a form action that still
  names a field.
- `clear_template` cleared the value of a signed field but kept the signature: the
  certification's lock (`/Perms /DocMDP`) still named it, so the saved file held it, with its
  appearance and the validation data. It now does what `remove_signatures` does with a signature
  taken out.
- `verify_signatures` did not list a signature held by a field whose type (`/FT /Sig`) a parent
  hands down: a certification was then accepted over it. It is now listed, under the field's full
  name, and refuses a certification. A signature field whose value is no dictionary no longer
  refuses one. Verifying, the long-term validation data, the refusal of a certification and
  `remove_signatures` read the same rule as `metadata()`.
- Signing, adding a field and clearing a template copied the full name of a field into each kid
  they queued, so a small form listing a kid many times under a long name took hundreds of
  megabytes. The names they keep while walking the field tree are bounded (16 MiB): past it,
  signing is refused (`LimitExceeded`) and the other two read the tree that far.
- In a tagged document, an annotation taken out of its page stayed reachable from the structure
  tree (its `/OBJR`), so a full save kept it and what it held: a field's value, a comment's text
  and author, a link's address. Flattening, redaction, `clear_template`, `apply_xfdf_with` with
  `remove_annotations`, `remove_signatures` and `clear_flattened_form` now take its reference out
  of the tree, the elements that leaves without kids (each written over with null, the root
  kept), and its entry in the parent tree. The annotations the pages still list keep theirs. Each
  of these operations unties every annotation no page lists, those taken out before it included,
  and refuses (`LimitExceeded`) a structure tree or parent tree past what it walks rather than
  leave references behind.

## [0.11.1] - 2026-12-05

### Fixed

- `remove_signatures` (0.11.0) left a signature in the file when a parent field held it and handed
  it down to the field taken out: the parent stayed in the form, with its value. A parent the
  fields taken out leave without kids now goes with them, with its value; a parent that keeps
  other kids keeps its value, which they still hold.

## [0.11.0] - 2026-12-05

### Added

- Signature fields can be taken out of a document by name (`remove_signatures` in Rust's
  `sealwax-annots` and in Python, `removeSignatures` in WebAssembly): the fields whose full name
  starts with a prefix, signed or empty, with their widgets, the certification's lock
  (`/Perms /DocMDP`) when one of them set it, and, once no field is left signed, the validation
  data (`/DSS`) and the form's signature flags. It returns how many fields were taken out. A
  document changed after it was signed can so be signed again in fields of the same names: saved
  in full, it no longer holds the signatures taken out, and an incremental save, which would keep
  them, is refused; the fields and widgets taken out lose their values and appearances, which a
  tagged document's structure tree may still reach. A signature of another name stays, but the
  full save rewrites the bytes it signed: `verify_signatures` then finds it broken, and signing
  the document again is refused; `/DSS` stays with it, with the certificates and revocation data
  gathered for the signatures taken out.

## [0.10.0] - 2026-12-01

### Added

- `sealwax-convert` is on crates.io. Its first version, 0.9.1, was published after the 0.9.1
  release, with that release's code. It converts a DOCX document to PDF (`docx_to_pdf`), laid out
  by docxide-pdf and written by `sealwax-compose`, tagged with its structure and bookmarks, and
  reports what the conversion left out. It needs Rust 1.97.
- DOCX conversion reports the fonts the document asks for that no face provides
  (`Converted::missing_fonts` in `sealwax-convert`, `missing_fonts` in the report of Python's
  `docx_to_pdf`). Python's `docx_to_pdf` takes fonts as file contents (`fonts`), looked for before
  `font_dirs` and the system's: a host without the document's fonts installed can supply them.
  With `system_fonts=False`, the system's fonts are left out, and a document converts the same on
  every machine.
- The fields of a form give the size of their text (`Field::font_size` in Rust, `font_size` in
  Python's `fields()`, `fontSize` in WebAssembly's): the one the default appearance of the widget
  sets (`/DA`), else the field's or its parents', else the form's. It is 0 when a viewer fits the
  text to the widget, and when nothing sets a size.
- The size of the text of a field a form already has can be set (`set_field_font_size` in Rust and
  in Python, `setFieldFontSize` in WebAssembly), for a text field, a combo box or a list box: 1 to
  1000 points, or 0 for a text a viewer fits to the widget. Only the size changes in the field's
  default appearance: its font and its colour stay, a widget with a default appearance of its own
  follows, and the form's is left as it was. A default appearance that sets no font is given
  Helvetica before its colour. A field holding a value is drawn again, in Helvetica as filling
  draws it. A form whose fields are fitted (`0 Tf`) can so be given a fixed size before it is
  filled, which viewers that do not keep a value typed into a fitted field need.
- A page is read line by line as a reader sees it (`text_lines` in Rust and in Python, `textLines`
  in WebAssembly): the lines of `text_blocks`, each joined to the one just before it in the content
  when it continues it at its height. `text_blocks` gives one line per cell of a table row, per
  part of a line a wide blank separates, as MuPDF does; `text_lines` gives `Dossier client 7 ans`
  for a row, a value aligned to the right with its label, and the whole line of a justified
  paragraph. Only a line and the next one in the content are joined: columns of prose written one
  after the other stay apart, and the cells of a table written column by column do too.
- Text drawn on a page can be turned, painted through and anchored (`angle`, `opacity` and
  `anchor` of `insert_text` in Python, of `Shape::Text` in Rust): a watermark across a page is one
  call. The angle turns the text around its point, counter-clockwise on the page as it shows; the
  anchor puts the point at the start, the middle or the end of each line's baseline, the middle
  and the end for Helvetica and Courier, whose widths are known. Without them, what is drawn is
  what it was, byte for byte.
- A text field says whether it is set a character a cell, in as many cells as its maximum length
  (`Field::comb` in Rust, `comb` in Python's and WebAssembly's `fields()`): its `Comb` flag, or its
  parents', which counts only with a maximum length, on a field that is neither multiline, nor a
  password, nor a file to select. Drawing a field's value follows the same rule.
- An encrypted document says what its issuer allows who opens it without the owner's password
  (`Encryption::permissions` and `Encryption::allows_filling_forms` in Rust; `permissions` in
  Python's and WebAssembly's `metadata()`): the `/P` integer, signed, however the file writes it,
  the revision that gives its bits their meaning, and whether filling its form is allowed, which
  bit 32 says in every revision and bit 256 from revision 3.
- A document says how many of its signature fields are signed (`Metadata::signed_signature_fields`
  in Rust, `signed_signature_fields` in Python's `metadata()`, `signedSignatureFields` in
  WebAssembly's): `has_signatures` is true for a blank form with an empty signature field too. A
  field is signed when its value, or the one a parent hands down to it, is a signature dictionary;
  the signatures are not verified.

### Changed

- In Rust, `Field` has two more public fields, `font_size` and `comb`: code that builds a `Field`
  itself has to give them.
- In Rust, `Shape::Text` has three more fields (`angle`, `opacity`, `anchor`): code that builds one
  gives them, `0.0`, `1.0` and `TextAnchor::Start` for a text drawn as before.
- In Rust, `Encryption` has one more public field, `permissions`, and `Metadata` one,
  `signed_signature_fields`.

### Fixed

- A superscript, a subscript or a note call stays in its line, and in its word when it is written
  against it: `1er janvier` is read as two words on one line, and `search` finds it. A glyph that
  followed on the line was taken for another line once it was raised or lowered by more than 0.4 em,
  which a style sheet's `super` does (0.48 em): `words` gave `1` and `er`, `text_blocks` three
  lines. It now stays in the line up to 0.7 em, and no further than the em of the smaller of the
  two glyphs: small text a line under a large letter is still another line.
- A default appearance whose font name is written against the operator before it
  (`1 0 0 rg/F1 12 Tf`, which a `/` allows) is read whole. The colour of such a field or free text
  was not found: flattening and filling drew its text black.
- Creating a field in a form that writes its `/Helv` or `/ZaDb` font in place in its resources
  (`/DR /Font`), not as an object of its own, keeps that font: it was replaced by plain Helvetica
  or ZapfDingbats, for every field of the form naming it.
- A signature field whose signature is on a parent is counted as signed, and one whose value is not
  a signature dictionary as empty, in the census of a document's form (`sealwax census`, and the
  refusal to optimize a signed document): only a value on the field itself was looked at, of any
  type.
- A document saved encrypted (`SaveOptions::encrypt` in Rust, `save(encryption=...)` in Python)
  with a cross-reference stream, the default, keeps its catalog out of the object streams, as qpdf
  does: readers exist that do not open an encrypted file whose catalog is compressed. The other
  objects stay in object streams, and a save that is not encrypted is unchanged.

## [0.9.1] - 2026-11-24

### Changed

- DOCX conversion (`docx_to_pdf` in Python) is laid out by docxide-pdf 0.22.0, from crates.io,
  instead of a fork: the marked content, structure tree and bookmarks it hands over are now part
  of docxide-pdf. The layout follows that release's changes.

### Fixed

- A font the subsetter would panic on no longer stops the WebAssembly module: it is left out as a
  font that cannot be subset. These are TrueType fonts whose composite glyphs bring a subset past
  65,535 glyphs, and CID-keyed CFF fonts with 256 font dictionaries. If a font is refused,
  `applyXfdf` leaves the document intact and other open WebAssembly documents stay usable.

## [0.9.0] - 2026-11-19

### Added

- Draw a JPEG or PNG on an existing page with `insert_image` in Rust and Python or
  `insertImage` in WebAssembly. The image fits inside a rectangle in default PDF user
  space and can also be stretched to fill it. JPEG bytes and PNG transparency are preserved.
- Python signing, verification, document timestamps and validation data accept `limits`.
  The timeout covers local processing and excludes calls to key providers and network services.

### Fixed

- Redaction reports an error when a form cannot be fully inspected. Applying marks is atomic
  and disables incremental saving, including when a mark removes only annotations.
- ECDSA signature timestamps use the encoded signature written to the PDF. Signature
  verification counts later revisions through their cross-reference chain.
- Incremental saves attach appended pages to the page tree. Page text, drawings and images
  reflect pending edits. Word extraction and search respect the bounding boxes of clipping paths.
- Grayscale conversion enforces the configured pixel budget. Page cost checks account for
  the resources inherited by shared forms and Type 3 glyph procedures.

## [0.8.0] - 2026-11-18

0.7.0 was tagged but not published. Its changes are released in 0.8.0.

### Added

- Page text extraction in Rust, Python and WebAssembly. `words` returns each word
  with its box and position within its block and line. `text_blocks` (`textBlocks`
  in JavaScript) returns the hierarchy. `search` returns oriented highlight
  quadrilaterals grouped by occurrence, including matches that span lines.
- The files a document embeds (`Document::attachments`; `attachments` in Python and
  WebAssembly): those of its `/EmbeddedFiles`, in the order of their keys, then those of its
  pages' file attachment annotations, each with its name, key, description, MIME type, size,
  dates, relationship to the document, and page and rectangle for an annotation's. One read
  (`attachment_data`; `attachmentData`), bounded by `max_stream_bytes`. A file embedded
  (`Document::add_attachment`, `NewAttachment`; `add_attachment`, `addAttachment`): compressed,
  its MIME type (guessed from its extension when not given), size, MD5 checksum and date in
  `/Params`, named in `/F` and `/UF`, with its description and `/AFRelationship`, added to
  `/EmbeddedFiles` and to the catalog's `/AF`: a document with a file added converts to
  PDF/A-3b that veraPDF passes. Refused for a document claiming PDF/A-1 or PDF/A-2, and for an
  `/EmbeddedFiles` that cannot be read whole, which rewriting would lose. `mime_type_for` and `is_mime_type`, which PDF/A conversion
  used on its own.
- The images a page draws (`sealwax_text::images`; `images` in Python and WebAssembly), in the
  order of its content, forms and inline images included: the box and matrix they are drawn
  with, their size in pixels, object, colour space family, bits per component, filters, and
  whether they are a stencil mask or masked. One extracted (`extract_image`; `extract_image` in
  Python, `extractImage` in WebAssembly): the JPEG or JPEG 2000 file it is stored as when it has
  no mask, decode array or other filter, else a PNG of its pixels with its soft mask as alpha.
  On a corpus of 98 documents, boxes are PyMuPDF's on every image compared; PyMuPDF also counts
  shadings and the images of soft masks, which are not images a page draws.
- A page's user unit set (`Document::set_user_unit`; `set_user_unit` in Python), on a document
  built or opened: `/UserUnit` written on the page, 1 taking it away; `geometry` reports it at
  once.
- A page's links and where they lead (`Document::links`; `links` in Python and WebAssembly):
  each link's rectangle, and a page of the document (destinations, named ones resolved, `GoTo`,
  `FirstPage` and `LastPage`), a URI, another file and its page, a named action, or what cannot
  be followed, with its action's type. Never a guess.
- The labels pages are shown with (`Document::page_labels`; `page_labels` in Python,
  `pageLabels` in WebAssembly): prefixes and numbers in decimal, roman numerals or letters, as
  `/PageLabels` gives them; `None` when the document gives none. Refused past 16 MiB of labels
  together.
- `sealwax-compose`: tagged documents. A composition may mark what its pages draw
  (`Item::BeginMarked`, `Item::EndMarked`: a structure element's content, by marked-content
  id, or an artifact, of pagination or another kind) and give the logical structure that ties
  it together (`Composition::structure`): elements of any standard type, each holding elements,
  marked content by page and id, and link areas, with alternate and actual text, language, ID,
  and table cell and list attributes. It is written as PDF tags it: the structure tree and its
  parent tree, `/StructParents` and `/Tabs /S` on the pages, `/StructParent` on the links,
  `/MarkInfo`. Marked sequences are balanced on each page and their ids renumbered from 0; what
  does not tie to the pages (an element listed twice or outside the tree, content not drawn, a
  link not written) is left out and counted. PDF/A level a keeps the tree.
- `sealwax-compose`: bookmarks (`Composition::outline`), each nested under the nearest one before
  it of a smaller level and leading to a height of its page; the document opens with them shown.
- `sealwax-compose`: an XMP packet with what the document information says, and
  `/DisplayDocTitle` in the viewer preferences, as PDF/UA asks. A layout that knows its document
  meets PDF/UA-1 claims it (`Info::pdf_ua`); the claim is written only when nothing was left out.
- `Limits::max_unpacked_bytes` (512 MiB by default): what a packaged document (a DOCX) may
  unpack to, all its parts together, as its archive declares them. A DOCX converted is checked
  against it before its layout, so a ZIP that expands without end is refused rather than
  exhausting the memory.
- In Python, `docx_to_pdf(docx_content, font_dirs=None, limits=None)`: a Word document converted
  to PDF, laid out by docxide-pdf, tagged with its structure and bookmarks, and what the
  conversion left out (`skipped`, `not_described`). ValueError when it cannot be laid out;
  `Limits(max_unpacked_bytes=...)` bounds what it unpacks to. The layout's time is not bounded:
  convert documents you do not trust with `sealwax.isolated`. Building the Python package now
  needs Rust 1.97.

### Changed

- `NewOutlineEntry` has a `top`: the height an entry leads to (`/XYZ`), or none for the whole
  page (`/Fit`, as before); it is no longer `Eq`. `Document::set_outline` takes time in
  proportion to the entries, not to their square.

### Fixed

- For vertical CID fonts, `glyphs` now reports the vertical writing origin,
  direction and advance in page coordinates.
- Redacting a second page of an encrypted document, or of one whose cross-reference was
  repaired, failed with `Unsupported`, about an incremental save the caller never asked for. The
  document is now read again with its objects written anew under their numbers.

### Security

- Redaction left tiling patterns in the file. A shape painted with one under an area went, or
  stayed with `paths` covered or kept, while the pattern and the images and text it draws stayed
  in the page's resources, after `rebuilt_for_redaction` too. Such a shape now goes whole,
  whatever `paths` asks, and a pattern nothing left paints with leaves the resources. That
  holds for a form painting with the pattern its content inherits, which is looked up where the
  colour was set (`scn`).
- The `/Alt`, `/ActualText` and `/E` of an image or a form tied to the structure by an object
  reference (`/StructParent`) now go when it loses content.

## [0.6.1] - 2026-11-18

### Security

- Redaction (`redact`, `apply_redactions`) left what it took out in the file, from 0.2.0 to
  0.6.0:
  - The form XObjects it copied, and the images it wrote anew or took out, stayed named in the
    page's resources: the original form, with the text taken out, and the original image, with
    the pixels blanked, were still saved, after `rebuilt_for_redaction` too. What the page no
    longer draws now leaves its resources.
  - The `/ActualText`, `/Alt` and `/E` standing for the content taken out stayed, and text
    extraction reads them in its place: in the properties of the marked-content sequences it was
    in, written in the content or named in the resources, and on the structure elements tied to
    those. They now go, from the elements' ancestors too; `Redacted::replacement_texts` counts
    the dictionaries that lost them.
- A redacted document refuses an incremental save, which kept the bytes it was opened from and
  what was taken out with them (`Document::mark_redacted`, `Document::is_redacted`).

## [0.6.0] - 2026-11-18

### Added

- In WebAssembly, `drawings(pageIndex, annotations)` and `glyphs(pageIndex, annotations)`, as in
  Python: the straight lines, rectangles and quads a page paints, and the glyphs it draws, in its
  default user space. Each line, rectangle and quad says whether it is filled, stroked or both
  (`filled`, `stroked`; a shape filled then stroked counts once, as both), and each line the
  subpath it belongs to (`subpath`), for a caller that reads a subpath whole: a box open on one
  side is three lines of one subpath. In Rust, `Drawings` gains `lines_painted`,
  `rectangles_painted` and `quads_painted` (`Painted`), and `lines_subpath`. Python's `drawings`
  is unchanged.
- `add_widget` gives a field a form has another widget (`addWidget` in WebAssembly,
  `sealwax_annots::add_widget` in Rust): the same field shown on several pages, or twice on one,
  one value for all, as real forms repeat a name or a date. A text field, combo or list box, or
  check box; the field keeps what it is (its kind, flags, value, maximum length, label, options),
  the widget takes the look of its first one, turned with its own page, and shows the field's
  value. A field that is one dictionary with its widget becomes that widget's parent, where it
  was in the form.

## [0.5.0] - 2026-11-18

### Added

- Documents built from nothing, as test fixtures are (`Document.new()` in Python): blank pages
  of a given size (`add_page`, A4 by default) and their crop box (`set_crop_box`, given as
  PyMuPDF's `set_cropbox` takes it); text in a standard font, not embedded, in WinAnsiEncoding
  (`insert_text`, `\n` starting a line the font's height below, as PyMuPDF writes it), lines
  and rectangles (`draw_line`, `draw_rect`), links to addresses (`add_link`), all placed on the
  page as it shows, as fields are, text upright; an outline (`set_outline`, as `outline` reads
  it back), the document information (`set_info`) and an XMP packet (`set_xmp`). In Rust,
  `Document::add_page`, `set_crop_box`, `set_outline`, `set_info`, `set_xmp`, and
  `sealwax_annots::draw_shapes` and `add_link`.
- `add_field` creates combo boxes (`combobox`, its options exported values and labels) and
  signature fields, gives any field the name shown to users (`label`, `/TU`) and a text field
  its maximum length (`max_length`). Fields a form has can be retouched: the name shown
  changed (`set_field_label`), a check box's checked state renamed, to a name of any bytes
  (`rename_button_state`), the appearances of a field's widgets taken away
  (`remove_field_appearances`).
- Saving encrypted with the standard security handler: RC4 with a 128-bit key, AES-128 or
  AES-256, an owner password, a user password or none, and the permissions granted
  (`save(encryption="aes-256", owner_password=..., user_password=..., permissions=4 | 256)` in
  Python, `SaveOptions::encrypt` in Rust). Read back by qpdf and PyMuPDF with either password.
  The randomness keys and initialization vectors take comes from the caller in Rust
  (`Encrypt::seed`), from the system in Python. sealwax itself opens a document of RC4 or
  AES-128 with its user password only, as hayro does.
- `metadata()` describes how a document is encrypted (`encryption`): its security handler, `/V`
  and `/R`, the length of its key and how its streams are encrypted (RC4, AES, none), as a
  string as PyMuPDF writes it (`Standard V5 R6 256-bit AES`) in Python and WebAssembly. None
  for a document that is not encrypted.

### Fixed

- A full save of a document whose catalog is no dictionary (a stream a later revision gave the
  catalog's number), its pages found by scanning the file, writes a catalog of its own over the
  page tree rebuilt. It wrote the object as found, which led to no page, and the save failed its
  read-back check. Found by fuzzing.

## [0.4.0] - 2026-11-17

### Added

- `sealwax-compose`: a new document written from laid-out pages (`compose` and `Composition`),
  for what another engine lays out (a word processor's document, HTML) to become a PDF that the
  rest of sealwax archives, fills and signs. Pages hold glyph runs, each glyph where the layout
  put it, paths filled and stroked, clips, transforms, linear gradients (in linear light, as Word
  draws them, or in sRGB), pictures already encoded (JPEG passed through) and link areas (to an
  address or a page). Fonts are embedded as subsets with their `ToUnicode` maps, TrueType or
  CFF outlines, from a file or a collection (`font`, cut by subsetter); a standard-14 font is
  written with the widths the layout measured. What cannot be written (a program that cannot
  be embedded or that the subsetter cannot cut, a glyph its font lacks, which PDF/A forbids
  showing as `.notdef`, a picture or its soft mask past `max_image_pixels`, a palette of no 1
  to 256 colours) is left out and counted (`Composed::skipped`); the deadline is checked as
  pages are written. A fuzz target covers the font programs.

### Changed

- A glyph's `size` and `bbox` (`glyphs`) are now those MuPDF gives. The size is the side of a
  square as large as an em square after the text and current transformation matrices, so an em
  stretched or squeezed (`Tz`, a text matrix `0.8 0 0 1`) is drawn at less than the font size.
  The box reaches from the font's descent to its ascent rather than from 0.2 to 0.8 em, at least
  an em tall: the font descriptor's, else the font's TrueType program's, else those of the font
  a standard font is drawn with, else 0.2 and 0.8 em, as measured against PyMuPDF. On a corpus
  of 98 documents (1.3 million glyphs), the box is PyMuPDF's to 1 point for all glyphs but 15,
  and the size to 0.5% for all but 20, against 25% and 96% of them before.
- A page rendered again (at another scale, in parts, after another page of the same document)
  reuses the fonts parsed and the glyphs drawn by the renders before it. Natively, pages of text
  render again 1.3 to 4 times faster; in Chrome, where filling the pixels weighs more, up to twice
  as fast as thumbnails and about a fifth faster at twice their size. Each thread keeps them for
  the document it rendered last, until it renders another, `release_cache()` in Python, or, in
  WebAssembly, a document freed. A scanned page's image is still decoded on every render.
- The fonts given for free texts (`TextFonts`; `fonts` and `default_font` in Python, `fonts` and
  `defaultFont` in WebAssembly) may be OpenType programs with CFF outlines, or collections (their
  first face), as well as TrueType programs: they are embedded as `sealwax-compose` embeds
  fonts. The subset now holds the glyphs used only, numbered from 1 (they kept their
  place among emptied ones): the PDF's bytes change, not what it draws or reads back. A program
  the subsetter cannot cut is refused, as one that cannot be read. In WebAssembly, where a panic
  cannot be caught, a program made to make the subsetter panic stops the module (see the
  WebAssembly README).

### Fixed

- `glyphs()`: a glyph of a font not embedded that is drawn with a font of other widths ends
  where the font's width puts it; it ended where the other font's glyph, stretched to that
  width, was scaled to end. A glyph an annotation draws names its font as written, as those
  of the page do, and a glyph drawn in a form that draws with several fonts gets the font it
  is drawn in.
- `drawings()` leaves out a line that goes nowhere (an `l`, or a curve made a line, ending where
  it starts, as written), as MuPDF does, unless it comes right after a move, where it stays a line
  of no length. Since 0.2.0 made degenerate curves lines, the outlines of letters drawn as paths
  added such lines: 6.7% more lines than PyMuPDF on a corpus of forms. A line of no length that
  is kept now comes as written, its ends equal.

## [0.3.0] - 2026-11-17

### Added

- A signing page's XFDF applied in WebAssembly (`doc.applyXfdf(xfdf, { flatten, removeAnnotations })`),
  with the code the server runs: the same document and XFDF give the same PDF, byte for byte, in
  the browser and in Python. Several XFDF apply one after the other, one per signed field.
- What applying an XFDF does to the document's own annotations, chosen
  (`sealwax_annots::apply_xfdf_with` and `ApplyOptions`; `remove_annotations` in Python,
  `removeAnnotations` in WebAssembly): flattened under the XFDF, kept as annotations, or taken out
  with the form, nothing of them painted: the pages show their content and the XFDF alone.
  Links stay.
- `Applied.pages` (`pages` in Python and WebAssembly): the pages an XFDF changed, from 0, those it
  draws on and those whose annotations were flattened or taken out, for a viewer to render again;
  `Applied.annotations_removed`.
- A part of a page rendered alone (`RenderOptions::clip` and `Clip`; `clip=(x, y, width, height)`
  in Python, `clip: { x, y, width, height }` in WebAssembly, for PNG and RGBA): the part of the
  whole page's image, in its pixels at the scale and turned as asked, its pixels those of the
  whole image there to rounding (the drawing moved by whole pixels: at most a level or two apart
  on edges, a sample of an image at a texel's border now and then). `max_render_pixels` counts
  the part's pixels, so that a page zoomed past the bound renders by parts. Each part interprets
  the page whole and decodes the images it shows: render the part a screen shows in one call
  rather than many small tiles.
- The XFDF of a signed field written (`xfdf::write_command`, `NewMark`, `NewPicture`, `NewText`;
  `xfdf_for` in Python, `xfdfFor` in WebAssembly): PNG stamps and free texts, in PDF user space,
  turned by quarter turns, with their name and custom data, in the command form a signing page
  sends (`<add>`), exactly what `apply_xfdf` reads and draws: read back before it is returned. The
  same marks give the same PDF as a web viewer's export of them.
- Free texts drawn with the TrueType fonts a caller gives (`ApplyOptions::fonts` and
  `TextFonts`; `fonts` and `default_font` in Python, `fonts` and `defaultFont` in WebAssembly):
  by the font the XFDF names (`Caveat`), and one for every other, embedded as a subset (a
  composite font, `Identity-H`, the glyphs used kept in their place, the program's widths, a
  `ToUnicode` map): each character the font has drawn as it is, and read back. A character it
  lacks is drawn as its `?` and counted; `.notdef` is never shown. The documents convert to PDF/A
  as before. Without fonts, Helvetica as before.
- Drawings (`<ink>`: signatures drawn by hand) in a signing page's XFDF drawn, where they were
  refused: each stroke a line through its points (round caps and joins, a single point a dot),
  in its colour and width, at most 500,000 points an XFDF; one turned, translucent or holding
  more than its strokes is refused. `Applied.inks` counts them; `NewInk` (`"ink"` marks in
  Python and WebAssembly) writes them.
- Free texts in Helvetica-Bold drawn in Helvetica-Bold, a standard font (its WinAnsiEncoding
  widths, Adobe's metrics), rather than in Helvetica; a program given for `Helvetica-Bold` takes
  its place.
- A font size for the text of a field created (`NewField::font_size` and `FIELD_FONT_SIZES`;
  `font_size` in Python, `fontSize` in WebAssembly), 1 to 1000 points: its `/DA` says it and its
  value is drawn at it. Without it the size is fitted to the field (`0 Tf`) as before, which some
  viewers (PDFium) do not keep a typed value in. A check box's mark stays fitted.

### Changed

- An XFDF mark turned by quarter turns (`rotation` 90, 180 or 270, as a signing page sets the
  page's own rotation on a turned page) is drawn turned counterclockwise within its rectangle, so
  that it shows upright on the page as shown; it was refused. Other angles are still refused.
- `Applied` is `#[non_exhaustive]`; `xfdf::Picture` and `xfdf::Text` have a `rotation`.
- A JPEG with two EXIF segments is turned as its first one says, as Chrome and Apple's ImageIO
  turn it, even when that one has no orientation; the last one decided. A phone writes one.

## [0.2.0] - 2026-11-17

### Added

- Pages turned in place (`Document::rotate_pages`; `rotate_pages` in Python, `rotatePages` in
  WebAssembly): `/Rotate` changes and the document keeps everything it has (outline, structure,
  information, metadata), unlike `arrange`, which makes a new one.
- Encrypted documents refused when asked (`OpenOptions::refuse_encrypted`; `refuse_encrypted` in
  Python, `refuseEncrypted` in WebAssembly, for opening, merging and inserting pages): an error of
  its own (`Error::Encrypted`, `PdfEncryptedError`), as sealwax saves documents unencrypted.
- The npm package under Node: its `node` export reads the module from the package and is ready
  once imported. After a panic, every call throws `SealwaxCrashedError` until `reset()` makes the
  module anew; a document opened before is refused rather than read in the new memory.
- Redaction (`sealwax_text::redact`; `Document.redact` in Python, `doc.redact` in WebAssembly):
  what a page draws under areas is taken out of its content, rather than covered. Glyphs: each
  string split into codes and each code placed as hayro reads it, a glyph whose box (its advance
  from 0.2 em below its baseline to 0.8 em above it, and its outline) an area overlaps taken out,
  an adjustment moving as far in its place so that nothing after it moves; text in a hidden layer
  too. Images: their pixels under the areas blanked (black, transparent in their soft mask), the
  image written anew in RGB or gray, or taken out whole (`images`: "pixels", "remove", "keep").
  Paths painted over an area: taken out when the area touches them, or covers them whole
  (`paths`: "touched", "covered", "keep"), a clipping path clipping still. A form XObject losing
  content is copied for the drawing that loses it, the others left whole.
- Redaction marks applied (`sealwax_annots::apply_redactions`; `Document.apply_redactions`,
  `doc.applyRedactions`): the other annotations flattened first, what the pages draw under the
  marks taken out, each mark's area painted with its interior colour (`/IC`) and its overlay
  text written, the marks and the links under them taken out. Follow with
  `rebuilt_for_redaction` and a full save.
- Annotations made with their appearance (`sealwax_annots::add_annotation`;
  `Document.add_annotation` in Python, `addAnnotation` in WebAssembly): ink, highlight (its
  colours multiplied, the text showing through), underline, strike out, squiggly, square, circle,
  line, polygon, polyline and free text, in the page's user space, with their colour, fill,
  width, opacity, author and contents. Every reader draws them alike, and flattening keeps them.
- PDF/A: a composite font without a program gets one when it is encoded `Identity-H` or
  `Identity-V` and its `ToUnicode` CMap says what its CIDs mean: the standard font that stands in
  for it (Arial's is Helvetica's), its glyphs put in the order of the CIDs (a CFF program read
  CID for glyph), each with the width `/W` gives it, so that no glyph moves. A font stays
  `font_not_embedded` when it has no `ToUnicode` (`composite_font_without_to_unicode`) or shows a
  CID the standard font has no glyph for (`composite_font_glyph_missing`): drawn blank, that text
  would be lost.
- Photos made pages (`sealwax_annots::photos_document`, `add_photo_pages`; `photos_to_pdf` and
  `Document.add_photo_pages` in Python, `photosToPdf` and `addPhotoPages` in WebAssembly): a
  US Letter sheet for each JPEG or PNG, portrait or landscape as the photo shows, half an inch of
  margin, the photo fitted without being stretched. A JPEG is embedded byte for byte
  (`DCTDecode`, its colour space read from its header, Adobe's inverted CMYK decoded); a PNG keeps
  its transparency; a JPEG's EXIF orientation becomes the page's rotation. The limits'
  `max_image_pixels` apply before anything is decoded; a photo that cannot be read gets no page
  and is reported.
- A WebAssembly build for browsers, web views and workers (`crates/sealwax-wasm`, built by its
  `build.sh` into the npm package `sealwax`): a `Document` class (open, geometry, fields read and
  filled, flattening, PNG rendering, metadata, outline, pages taken out, saving) and functions on
  bytes, with the package's own error classes. The limits' deadline reads its clock through
  `web-time`, which is `std`'s on every other target.
- Pages arranged and documents put together with their forms: `Document::compose` (pages of
  several documents, in any order, each turned), `Document::arrange` (turning, deleting, moving,
  reordering and taking out pages in one call) and `Document::insert`; in Python
  `Document.arrange`, `Document.insert_pages` and `merge_bytes(flatten=False)`, in WebAssembly
  `arrange`, `insertPages` and `mergeBytes({ flatten: false })`. Each field keeps its widgets on
  the pages copied, and only those; a top field an earlier document already names becomes
  `name (2)`.
- What goes with a flattening another engine makes: `own_page_boxes` writes on each page the
  boxes and rotation it inherits (an engine that does not look for them there flattens a Legal
  page to Letter), `clear_flattened_form` takes out the hidden widgets and the form left behind
  (and refuses when a visible widget remains), `has_redaction_marks` finds `/Redact`
  annotations (an unreadable PDF counting as marked, given as bytes), and
  `rebuilt_for_redaction` makes a document of the pages alone, which keep only what draws them,
  without widgets or hidden annotations, their optional content kept. In Python and in
  WebAssembly too.
- Rendering for a canvas: `sealwax_raster::render` gives RGBA pixels opaque over white (what
  `ImageData` takes), turns the page by quarter turns added to its rotation (the very image of
  the page carrying that rotation), and stops between its steps once `cancelled` says so,
  drawing nothing. Python: `render_rgba` and `quarter_turns`; WebAssembly: `renderRgba`
  (a `Uint8ClampedArray`; cancelled through an `Int32Array` over a `SharedArrayBuffer`) and
  `quarterTurns`.
- Fields created on a page (`sealwax_annots::add_field`): a text field, a date field (with
  Acrobat's `yyyy-mm-dd` date actions) or a check box, named, required or not, placed at a
  rectangle given on the page as it shows (rotation applied, from the crop box's top-left
  corner), with a gray border and no background, turned with the page so that its text reads
  upright. A name the form already has is refused (`Error::FieldNameTaken`,
  `FieldNameTakenError` in Python and WebAssembly).
- `fill_fields` says what it did with each name: refused, the field left as it was
  (`Filled::refused`: no field of that name on the pages, a signature or push button, a check box
  or radio button given a state none of its widgets has, a state given as text while the document
  spells it otherwise included), or written, with the value the field held before
  (`Filled::written`). `fill_fields_with` takes `FillOptions`: `keep_filled` leaves a field
  holding another value as it is (`Filled::kept`), `strict` refuses what a reader would not let a
  person type (a read-only field, a text longer than its maximum length or with characters its
  font cannot draw, a choice the field does not offer). `unfill_fields` gives each field written
  its previous value back, but those changed since. `Field::editable` tells a combo box that
  takes typed text. In Python (`keep_filled`, `strict`, `unfill_fields`) and WebAssembly
  (`keepFilled`, `strict`, `unfillFields`) too.
- A filled form made a template again (`clear_template`, `template_content`; `clear_template`
  and `template_content` in Python, `clearTemplate` and `templateContent` in WebAssembly): every
  field cleared with its empty appearance drawn, the XFA form taken out, the annotations a person
  added over the pages taken out (markup and their pop-ups; links and widgets stay) unless asked
  to keep them, the information's title set and its author, subject and keywords taken out with
  the XMP metadata. A full save leaves the values and appearances replaced out of the file.

### Changed

- The WebAssembly module is built with WebAssembly SIMD and optimized by Binaryen
  (`wasm-opt -Oz`): 7.7 MB to 4.4 MB, 2.32 MB to 1.98 MB gzipped. It needs an engine with SIMD
  (Chrome and Edge 91, Firefox 89, Safari 16.4, Node 16.4). Its optional parameters are declared optional (`options?:`), and its
  declarations are compiled by the package's tests.
- `fill_fields` gives a check box or radio button the state the value means: its name (bytes
  or text, `Français` finding `/Fran#E7ais`), the export value of a widget (`/Opt`), a word that
  unchecks (`off`, `no`, `false`, `0`, `non`…) or, for a button with one state besides `Off`, a
  word that checks (`yes`, `on`, `true`, `1`, `x`, `oui`…) whatever that state is named;
  `True` and `False` in Python and WebAssembly. A value that means no state, or could mean
  several, leaves the button as it was and is reported, where it turned it `Off`; signature
  fields and push buttons named are reported too.
- `fill_fields` draws a text field's appearance turned as its widget is (`/MK /R`): on a turned
  page, the value reads upright where it shows.
- `Document::push_page` keeps the `/Rotate` the page it adds holds in its geometry, and
  `Document::empty_with` starts an empty document held to given limits.
- Glyphs, drawings and PDF/A tagging keep the fonts they parsed from one call to the next: each
  thread keeps them for the document it read last (`release_cache()` drops them). On a document
  embedding ten whole TrueType fonts, reading a page's glyphs went from 23 ms to 1.3 ms.
- Checking a page against the limits decodes a stream other pages share (a font program) once
  per document, and opening a document finds its structure streams with a vectorised search.
- A modified document is saved and read again once for what reads its pages (rendering), until
  it changes again: `Document::reopened_if_modified` keeps that copy, and returns it shared.
- Drawings count as MuPDF's in two more cases: a box filled with its fourth side drawn back to
  its start, without `h`, is four lines (stroked only, it stays a rectangle); a curve whose
  control points lie on its ends is a line.

### Fixed

- The package's TypeScript declarations compile again: `RenderedPage` was left open.
- A word inside an array of a content stream is read as an operand, as readers read it
  (`[(a) 0 Tc (b)] TJ` is one `TJ`): such text gets its font named in `glyphs`.
- Pages taken out (`extract_pages`, `append_page_range`) no longer carry the widgets of the pages
  left out, with their appearances, that a field on a page kept led to.

## [0.1.0] - 2026-11-16

The first release.

### Added

- Documents:
  - opening, including damaged files and encrypted ones (with their password);
  - page count and page geometry;
  - what a document says about itself (version, encryption, linearization, form and signature
    fields, PDF/A claim, document information), never failing;
  - the outline, flat, with named destinations resolved;
  - pages taken out into a new document;
  - full saves (cross-reference streams or tables) and incremental saves;
  - text strings (document information, outline titles, field names, labels and values,
    `/ActualText`) read as MuPDF reads them, UTF-8 without a byte order mark and UTF-16LE
    included; PDF/A conversion rewrites such document information in UTF-16BE, so that its XMP
    packet and a validator reading by the letter of the standard agree.
- PDF/A-3 conversion at levels b, u and a: output intent, embedded fonts, font programs made
  consistent with their dictionaries (TrueType, CFF and Type 1), Unicode mapping, embedded files
  described and associated, metadata, and tagging of untagged documents.
- Form fields: read as their widgets place them, filled (appearances drawn, button state names
  kept to the byte) and read back; flattening of the fields alone.
- Annotations: flattening, with appearances drawn where missing; XFDF from web signing pages;
  merging.
- PAdES signatures:
  - certification and approvals, signed outside the library with RSA (PKCS #1 v1.5 or PSS) or
    ECDSA, over SHA-256, -384 or -512;
  - RFC 3161 timestamps (B-T);
  - long-term validation data (B-LT);
  - document timestamps (B-LTA), and validation data for them;
  - an integrity check of the signatures a document holds (byte range, digest, value,
    timestamp, revisions since); nothing is signed or added over one that is not intact.
- Text: the glyphs a page draws, in the order of its content (forms, Type 3 fonts, annotations
  on request), with their text, origin, advance, box, size, direction, font, and whether they are
  invisible, drawn again over themselves, or replaced by an `/ActualText` (from marked content or
  the structure tree). The straight lines and rectangles a page paints (annotations on request),
  as MuPDF's drawings count them: subpaths closed with their last side, closed boxes as
  rectangles, a shape filled then stroked once, shadings left out.
- Rendering: one page to a colour PNG at any scale (annotations and field values included), and
  every page to a grayscale PDF. `Limits::max_render_pixels` bounds a rendered page.
- Lossless optimization.
- `Limits`: bounds and a deadline for every operation, checked before pages are interpreted;
  streams counted at every stage of their filters before they are decoded.
- Python bindings (Python 3.12+): every operation, signatures with signers written in Python,
  HTTP clients for timestamp and revocation, and `isolated` to run an operation in its own process.
- `sealwax` command line (`render` and `glyphs` among its commands), fuzz targets, and benches
  for hostile inputs and output validation, with comparisons against PyMuPDF's text, drawings
  and speed, and PDFium's rendering.

[Unreleased]: https://github.com/sealwax/sealwax/compare/v0.16.0...HEAD
[0.16.0]: https://github.com/sealwax/sealwax/compare/v0.15.0...v0.16.0
[0.15.0]: https://github.com/sealwax/sealwax/compare/v0.14.1...v0.15.0
[0.14.1]: https://github.com/sealwax/sealwax/compare/v0.14.0...v0.14.1
[0.14.0]: https://github.com/sealwax/sealwax/compare/v0.13.0...v0.14.0
[0.13.0]: https://github.com/sealwax/sealwax/compare/v0.12.0...v0.13.0
[0.12.0]: https://github.com/sealwax/sealwax/compare/v0.11.1...v0.12.0
[0.11.1]: https://github.com/sealwax/sealwax/compare/v0.11.0...v0.11.1
[0.11.0]: https://github.com/sealwax/sealwax/compare/v0.10.0...v0.11.0
[0.10.0]: https://github.com/sealwax/sealwax/compare/v0.9.1...v0.10.0
[0.9.1]: https://github.com/sealwax/sealwax/compare/v0.9.0...v0.9.1
[0.9.0]: https://github.com/sealwax/sealwax/compare/v0.8.0...v0.9.0
[0.8.0]: https://github.com/sealwax/sealwax/compare/v0.6.1...v0.8.0
[0.6.1]: https://github.com/sealwax/sealwax/compare/v0.6.0...v0.6.1
[0.6.0]: https://github.com/sealwax/sealwax/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/sealwax/sealwax/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/sealwax/sealwax/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/sealwax/sealwax/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/sealwax/sealwax/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/sealwax/sealwax/releases/tag/v0.1.0
