# sealwax for the browser

sealwax is a PDF library written in Rust. This package is sealwax compiled to WebAssembly, for
browsers, web views, workers and Node: read and fill forms, flatten, render pages, read their
lines and text, merge, extract and turn pages, redact, save. It works on bytes in memory and never reaches the network.

```js
import init, { Document, PdfError } from "sealwax";
import wasmUrl from "sealwax/sealwax_bg.wasm?url"; // Vite; serve the file from your own origin

await init({ module_or_path: wasmUrl });

const doc = Document.fromBytes(new Uint8Array(await file.arrayBuffer()), {
  limits: { timeoutMs: 10_000 },
});
console.log(doc.pageCount(), doc.geometry());
doc.fillFields({ name: "Sample", agree: "Yes" });
doc.rotatePages([[0, 1]]); // a quarter turn clockwise, in place
const pdf = doc.save(); // Uint8Array
```

`init` takes the URL of `sealwax_bg.wasm`, its bytes, or a compiled `WebAssembly.Module`; nothing
is fetched from elsewhere. It works the same in a Web Worker, where long operations keep the page
responsive.

The module uses WebAssembly SIMD: Chrome and Edge 91, Firefox 89, Safari 16.4 (iOS 16.4) and
Node 16.4 or later. An older engine refuses to compile it (`WebAssembly.CompileError` from
`init`).

## Node

Under Node, the package's `node` export reads `sealwax_bg.wasm` from the package itself and is
ready once imported: no `init` to call (calling it changes nothing). Node's `fetch` does not read
`file:` URLs, which is what the browser entry would do.

```js
import { Document, mergeBytes } from "sealwax";
```

## Errors

Every failure about a document is an instance of `PdfError`, or of a class under it:
`PdfReadError` (not a PDF that can be read), `PdfEncryptedError` (under `PdfReadError`: an
encrypted document refused), `PdfEncryptionNotKeptError` (`save({ encryption: "keep" })` cannot keep
it), `PdfPasswordError`, `PdfLimitError` (its `limit` names the bound
passed), `PdfTimeoutError` (the deadline), `XfdfError`, `FieldNameTakenError`. An argument out of
range is a `RangeError`. No message quotes a document's content.

## Encrypted documents

A document protected by an owner password only (its user password empty) opens without one, as in
every viewer, and sealwax saves documents unencrypted: a copy of it loses its protection.

`save({ encryption: "keep" })` keeps it: the same method, passwords and permissions, so that a form
its issuer allows to fill and not to modify stays so once filled. A document that was not encrypted
is saved so; `arrange`, `extractPages`, `insertPages`, `mergeBytes` and `rebuiltForRedaction` make a
new document, without encryption, whatever it is made of. It throws `PdfEncryptionNotKeptError` when
the document asks for a password to open, even if it was given, or is not encrypted, all of it, with
RC4, AES-128 or AES-256.

To refuse encrypted documents instead, pass `refuseEncrypted: true` to `Document.fromBytes`,
`mergeBytes` or `insertPages`: they throw `PdfEncryptedError`.

## Pages

`rotatePages` turns pages in place: the document keeps everything it has (outline, structure,
information). `arrange`, `extractPages`, `insertPages` and `mergeBytes` make a new document of
the pages, their form kept; `arrange` refuses a page listed twice.

## Signed fields (XFDF)

`applyXfdf` draws into the pages the XFDF a signing page exports (its `<add>`: PNG stamps, free
texts and signatures drawn by hand, turned by quarter turns when a page is), with the code a server running sealwax uses
for the final PDF: what shows on screen is what the final PDF holds. The document's own
annotations are flattened first (`flatten`, true unless said otherwise), or taken out
(`removeAnnotations`); apply one XFDF per signed field, one after the other. The result's `pages`
lists the pages to render again.

```js
for (const xfdf of storedXfdfs) {
  const { pages } = doc.applyXfdf(xfdf);
  pages.forEach(renderPage);
}
```

`xfdfFor` writes the XFDF of the fields a signer just signed (PNG stamps, free texts and drawings, in PDF
user space, `rotation` the page's own on a turned page), exactly what `applyXfdf` reads: send it
to the server, apply it here to show it.

```js
const xfdf = xfdfFor([{ kind: "stamp", pageIndex, rect, rotation, name: id, png, customData: { fieldId } }]);
doc.applyXfdf(xfdf);
```

Free texts are drawn in Helvetica, the characters it lacks as `?`, unless TrueType fonts are
given: `fonts` by the name the XFDF gives (`{ Caveat: bytes }`), `defaultFont` for every other.
The font is embedded with the glyphs used, and the text reads back as typed.

## Zoom

A page shown larger than the screen renders by the part that shows: `clip` takes a rectangle in
pixels of the whole page's image at that scale (turned as asked), from its top-left corner, and
`maxRenderPixels` counts its pixels alone. Each call interprets the page whole and decodes the
images the part shows: render what the screen shows in one call (with a margin to scroll into)
rather than many small tiles, and cancel a part that leaves the screen with `cancel`. The fonts
parsed and the glyphs drawn are kept for the next call on the document rendered last, until it
is freed or another document is rendered: a page rendered again is faster.

```js
const view = doc.renderRgba(page, 3 * devicePixelRatio, {
  clip: { x: scrollLeft, y: scrollTop, width: canvas.width, height: canvas.height },
});
```

## Lines and text

`drawings` and `glyphs` read what a page draws, in its default user space (unrotated, y up; the
page's boxes and rotation in `geometry()` place it on the page as shown): its straight lines,
rectangles and quads, each filled, stroked or both, and its glyphs with their text, box, size and
font. The lines of one subpath share their `subpath`: a box open on one side is three lines of one
subpath.

```js
const { rectangles } = doc.drawings(pageIndex);
const outlined = rectangles.filter((r) => r.stroked).map((r) => r.box);
const text = doc.glyphs(pageIndex).map((g) => g.text ?? "").join("");
```

`words(pageIndex)` returns words with their boxes and zero-based block, line and
word indices. `textBlocks(pageIndex)` returns the same words grouped into lines
and blocks, a line starting at a wide blank (a cell of a table row is a line).
`textLines(pageIndex)` returns the lines as a reader sees them, a row on one
line. `search(pageIndex, needle)` returns an array per occurrence, with
one quad per matched line. Its four points are top-left, top-right, bottom-left
and bottom-right relative to the writing direction. All three methods accept a
final boolean to include annotation appearances (default `false`). They read the current
page and omit character boxes outside the page crop or the bounding boxes of active
clipping paths, including form and annotation appearance boxes. Invisible OCR text
inside these bounds remains searchable.

`doc.insertImage(0, [36, 36, 180, 108], imageBytes)` draws JPEG or PNG bytes over the
first page. The rectangle gives the left, bottom, right and top edges in default PDF
user space, before page rotation. The image is centered and keeps its proportions.
Pass `false` as the fourth argument to fill the rectangle. JPEG orientation and PNG
transparency are honored, and the document's `maxImagePixels` applies.

## Limits and panics

Every operation runs within bounds (operators, image pixels, decoded bytes, annotations, rendered
pixels) and an optional deadline, `timeoutMs`, counted from the call that opens the document.
They are the first line of defence against hostile files, not a sandbox.

If a font cannot be subset, `applyXfdf` throws a `RangeError` and keeps the document as it was.

A panic cannot unwind in WebAssembly. If the module panics, every call then throws `SealwaxCrashedError` (not a
`PdfError`: the document is not the cause it names) and `isCrashed()` says so, until `reset()`
makes the module anew (`await reset(source)`, `source` as `init` takes it; under Node, none). The
documents opened before are lost: using one throws `SealwaxCrashedError`; open them again. To keep
a page's other work going while a document is processed, run sealwax in a worker you can
terminate.

## TypeScript

The declarations name `Symbol.dispose` (documents can be used with `using`): compile with the
`esnext.disposable` library (`"lib": ["es2022", "esnext.disposable", "dom"]`), or a later one.

## Licence

MIT OR Apache-2.0. `THIRD_PARTY_NOTICES.md` and `licenses/` list the code and data of others
compiled into the module.
