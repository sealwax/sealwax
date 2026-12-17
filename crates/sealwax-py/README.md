# sealwax for Python

Python bindings of [sealwax](https://github.com/sealwax/sealwax), a PDF library written in Rust.

- Read PDF documents and their page geometry.
- Fill and flatten annotations, apply XFDF.
- Convert to PDF/A-3 (levels b, u and a).
- Sign with PAdES signatures, timestamps, long-term validation data and document timestamps
  (up to B-LTA). The key stays in your HSM: any object with `sign_digest` signs.
- Check the integrity of the signatures a document holds.
- Convert Word documents (DOCX) to PDF, tagged with their structure and bookmarks, laid out by
  [docxide-pdf](https://github.com/sverrejb/docxide-pdf). Fonts are those installed, and the
  directories you name first.
- Convert static [HTML to PDF](#html-to-pdf) with print styles and embedded resources.

sealwax works with the interpreter lock released, within `Limits` that bound what a hostile document
may cost, and can run an operation in a process of its own, with a memory cap
(`sealwax.isolated`).

```python
import sealwax

data = open("in.pdf", "rb").read()
archived, report = sealwax.pdfa_convert(data, level="3a", limits=sealwax.Limits(timeout=60))

# The layout's own time is not bounded: a document you do not trust converts in a process of
# its own.
docx = open("in.docx", "rb").read()
pdf, report = sealwax.isolated(sealwax.docx_to_pdf, docx, timeout=60, memory=2 << 30)
```

Licensed under MIT OR Apache-2.0, at your option.


`Document.words`, `Document.text_blocks`, `Document.text_lines` and `Document.search` read the
current page, including pending edits. They omit character boxes outside the page crop or the
bounding boxes of active clipping paths, including form and annotation appearance boxes.
`text_blocks` starts a line at a wide blank (a cell of a table row is a line); `text_lines`
gives the lines as a reader sees them, a row on one line.
Invisible OCR text inside these bounds remains searchable.

`sign`, `verify_signatures`, `add_document_timestamp` and `add_validation_data` accept
a keyword-only `limits` argument. Explicit limits are checked before contacting a key
provider or network service. The deadline counts local PDF processing, including hashing.
Configure network and HSM timeouts on those clients.

`doc.insert_image(0, (36, 36, 180, 108), image_bytes)` draws a JPEG or PNG over the
first page. The rectangle gives the left, bottom, right and top edges in default PDF
user space, before page rotation. The image is centered and keeps its proportions.
Pass `keep_proportion=False` to fill the rectangle. JPEG orientation and PNG transparency
are honored, and the document's `max_image_pixels` applies.

## HTML to PDF

`html_to_pdf(html, *, css=None, limits=None)` takes a string containing HTML or a fragment.
[Umbruch](https://github.com/manuel-rhdt/umbruch) lays it out using print media, installed fonts
and bundled fallback fonts. The optional CSS string precedes the document's styles in the cascade.
Sealwax embeds the shaped text and writes the PDF, including heading bookmarks and links.

```python
import sealwax

pdf, report = sealwax.html_to_pdf(
    "<h1>Monthly report</h1><p>120 entries</p>",
    css="""
        @page {
            size: A4;
            margin: 20mm;
            @bottom-center { content: "Page " counter(page) " / " counter(pages) }
        }
    """,
)
```

- `report["skipped"]` counts items omitted by the PDF writer. `report["not_described"]` counts
  drawing operations and links the adapter could not represent, plus external image and stylesheet
  references in HTML. `report["missing_glyphs"]` indicates whether layout lacked any characters.
  The report cannot detect every CSS property or resource ignored by the layout engine.
- Supply resources as `data:` URIs. The converter runs no JavaScript and has no base directory or
  network client. Links to page anchors and HTTP, HTTPS, mail and telephone addresses are retained.
- Use `@page` margin boxes for repeating text. CSS `position: running(...)` and `element(...)`
  do not repeat a footer in this version. Screen media and tagged PDF output are unsupported.
  Group opacity is applied to individual objects. Masks, filters and some gradients may be lost.
- `limits.max_unpacked_bytes` covers the combined UTF-8 length of HTML and CSS. The timeout
  is checked around layout and during PDF creation. Layout and painting cannot be interrupted
  mid-call. For untrusted input, run the operation in its own process with time and memory bounds
  (the memory cap applies on Linux).

```python
pdf, report = sealwax.isolated(
    sealwax.html_to_pdf, html, css=css, timeout=60, memory=2 << 30
)
```
