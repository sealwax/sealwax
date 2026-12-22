// The npm package as a caller uses it, run by Node's test runner on what build.sh wrote:
//
//   crates/sealwax-wasm/build.sh && node --test crates/sealwax-wasm/tests/package.test.mjs
//
// Documents are built here, never read from a corpus.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const pkg = new URL("../pkg/", import.meta.url);
const sealwax = await import(new URL("index.js", pkg));
const { Document, PdfError, PdfLimitError, PdfReadError, PdfTimeoutError, mergeBytes } = sealwax;
await sealwax.default({ module_or_path: readFileSync(new URL("sealwax_bg.wasm", pkg)) });

/** A PDF of `objects` (numbered from 1, the first the catalog) with an exact xref table. */
function build(objects, trailer = "") {
  const encoder = new TextEncoder();
  const parts = [encoder.encode("%PDF-1.7\n")];
  let length = parts[0].length;
  const offsets = [];
  objects.forEach((body, index) => {
    offsets.push(length);
    const part = encoder.encode(`${index + 1} 0 obj\n${body}\nendobj\n`);
    parts.push(part);
    length += part.length;
  });
  const xref = length;
  let tail = `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n`;
  for (const offset of offsets) {
    tail += `${String(offset).padStart(10, "0")} 00000 n \n`;
  }
  tail += `trailer\n<< /Size ${objects.length + 1} /Root 1 0 R ${trailer} >>\nstartxref\n${xref}\n%%EOF\n`;
  parts.push(encoder.encode(tail));
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const part of parts) {
    out.set(part, at);
    at += part.length;
  }
  return out;
}

function stream(content) {
  return `<< /Length ${content.length} >>\nstream\n${content}\nendstream`;
}

/** One page with a text field `name` and a check box `agree`. */
function form() {
  return build([
    "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R 5 0 R] /DA (/Helv 0 Tf 0 g) >> >>",
    "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots [4 0 R 5 0 R] /Contents 6 0 R >>",
    "<< /Type /Annot /Subtype /Widget /FT /Tx /T (name) /Rect [100 700 300 720] /P 3 0 R /F 4 >>",
    "<< /Type /Annot /Subtype /Widget /FT /Btn /T (agree) /Rect [100 650 112 662] /P 3 0 R /F 4 " +
      "/AP << /N << /Yes 7 0 R /Off 7 0 R >> >> /AS /Off >>",
    stream("0 0 m 100 100 l S"),
    "<< /Type /XObject /Subtype /Form /BBox [0 0 12 12] /Length 0 >>\nstream\n\nendstream",
  ]);
}

test("a document opens, says what it is, and saves", () => {
  const doc = Document.fromBytes(form());
  assert.equal(doc.pageCount(), 1);
  const [page] = doc.geometry();
  assert.deepEqual(page, {
    pageNumber: 1,
    cropBox: [0, 0, 612, 792],
    mediaBox: [0, 0, 612, 792],
    rotation: 0,
    userUnit: 1,
  });
  assert.equal(doc.metadata().hasForms, true);
  assert.equal(doc.metadata().permissions, null);
  assert.equal(doc.metadata().signedSignatureFields, 0);
  const saved = doc.save();
  assert.ok(saved instanceof Uint8Array);
  assert.equal(new TextDecoder().decode(saved.slice(0, 5)), "%PDF-");
  assert.equal(Document.fromBytes(saved, { pageCount: [1, 1] }).pageCount(), 1);
  assert.ok(doc.save({ xref: "table" }).length > 0);
});

test("fields are read, filled and read back", () => {
  const doc = Document.fromBytes(form());
  const fields = doc.fields();
  assert.deepEqual(
    fields.map((f) => [f.name, f.kind, f.pageNumber]),
    [
      ["name", "text", 1],
      ["agree", "checkbox", 1],
    ],
  );
  assert.deepEqual(fields[1].buttonStates, [new TextEncoder().encode("Off"), new TextEncoder().encode("Yes")]);
  assert.deepEqual(fields.map((f) => f.comb), [false, false]);
  const filled = doc.fillFields({ name: "Équipe", agree: new TextEncoder().encode("Yes"), nobody: "x" });
  assert.deepEqual(filled, {
    occurrences: 2,
    charactersReplaced: 0,
    refused: ["nobody"],
    kept: [],
    written: { agree: { value: "Yes", previous: "Off" }, name: { value: "Équipe", previous: "" } },
  });
  assert.ok(doc.isModified());
  const reopened = Document.fromBytes(doc.save());
  assert.deepEqual(reopened.fieldValues(), { name: ["Équipe"], agree: ["Yes"] });
  assert.deepEqual(reopened.fillFields({ agree: "Maybe" }).refused, ["agree"]);
  assert.equal(reopened.fillFields({ agree: false }).written.agree.value, "Off");
  assert.equal(reopened.fillFields({ agree: true }).written.agree.value, "Yes");
  // Kept: a field holding another value; written: one given the value it holds.
  const kept = reopened.fillFields({ name: "Nouveau", agree: "Yes" }, { keepFilled: true });
  assert.deepEqual([kept.kept, Object.keys(kept.written)], [["name"], ["agree"]]);
  const again = reopened.fillFields({ name: "Nouveau" });
  assert.deepEqual(reopened.unfillFields(again.written), []);
  assert.deepEqual(reopened.fieldValues().name, ["Équipe"]);
  assert.throws(() => reopened.unfillFields({ name: { value: "x" } }), RangeError);
  assert.equal(reopened.templateContent().fields, 2);
  assert.deepEqual(reopened.clearTemplate({ title: "Modèle" }), { fields: 2, annotationsRemoved: 0 });
  assert.deepEqual(Document.fromBytes(reopened.save()).fieldValues(), { name: [""], agree: ["Off"] });
});

test("a page renders to PNG, pages merge and are taken out", () => {
  const doc = Document.fromBytes(form());
  const png = doc.renderPng(0, 0.25);
  assert.deepEqual([...png.slice(1, 4)], [0x50, 0x4e, 0x47]);
  const merged = Document.fromBytes(mergeBytes([form(), form()]));
  assert.equal(merged.pageCount(), 2);
  assert.equal(Document.fromBytes(merged.extractPages(1, 2)).pageCount(), 1);
  assert.equal(Document.fromBytes(sealwax.flattenBytes(form())).fields().length, 0);
});

test("failures are the package's own errors, without a document's content", () => {
  assert.throws(() => Document.fromBytes(new TextEncoder().encode("not a pdf")), (error) => {
    assert.ok(error instanceof PdfReadError && error instanceof PdfError && error instanceof Error);
    assert.equal(error.name, "PdfReadError");
    return true;
  });
  assert.throws(() => Document.fromBytes(form()).renderPng(3, 1), RangeError);
  const busy = build([
    "<< /Type /Catalog /Pages 2 0 R >>",
    "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R >>",
    stream("q q q Q Q Q"),
  ]);
  const limited = Document.fromBytes(busy, { limits: { maxOperators: 3 } });
  assert.throws(() => limited.renderPng(0, 1), (error) => {
    assert.ok(error instanceof PdfLimitError);
    assert.equal(error.limit, "max_operators");
    return true;
  });
  assert.throws(() => Document.fromBytes(busy, { limits: { maxOperators: -1 } }), RangeError);
  const small = Document.fromBytes(form(), { limits: { maxRenderBytes: 1 } });
  assert.throws(() => small.renderPng(0, 1), (error) => {
    assert.ok(error instanceof PdfLimitError);
    assert.equal(error.limit, "max_render_bytes");
    return true;
  });
});

test("the deadline holds without the clock panicking", async () => {
  const doc = Document.fromBytes(form(), { limits: { timeoutMs: 1 } });
  await new Promise((resolve) => setTimeout(resolve, 5));
  assert.throws(() => doc.renderPng(0, 1), (error) => {
    assert.ok(error instanceof PdfTimeoutError && error instanceof PdfLimitError);
    assert.equal(error.limit, "deadline");
    return true;
  });
  // A generous one lets the work through.
  assert.ok(Document.fromBytes(form(), { limits: { timeoutMs: 60_000 } }).renderPng(0, 0.1).length > 0);
});

test("the package names its version", () => {
  assert.match(sealwax.version(), /^\d+\.\d+\.\d+/);
});

/** Three pages; field `name` has a widget on pages 1 and 2, field `city` one on page 3. */
function threePages() {
  const widget = (parent, page) =>
    `<< /Type /Annot /Subtype /Widget /Parent ${parent} 0 R /P ${page} 0 R /Rect [10 10 110 30] /F 4 >>`;
  const page = (contents, annot) =>
    `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 400] /Contents ${contents} 0 R /Annots [${annot} 0 R] >>`;
  return build([
    "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [9 0 R 12 0 R] /DA (/Helv 0 Tf 0 g) >> >>",
    "<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 >>",
    page(6, 10),
    page(7, 11),
    page(8, 13),
    stream("BT (p0) Tj ET"),
    stream("BT (p1) Tj ET"),
    stream("BT (p2) Tj ET"),
    "<< /FT /Tx /T (name) /Kids [10 0 R 11 0 R] >>",
    widget(9, 3),
    widget(9, 4),
    "<< /FT /Tx /T (city) /Kids [13 0 R] >>",
    widget(12, 5),
  ]);
}

test("pages are arranged, inserted and merged with their forms", () => {
  const doc = Document.fromBytes(threePages());
  const arranged = Document.fromBytes(doc.arrange([[2, 1], 0]));
  assert.deepEqual(arranged.geometry().map((g) => g.rotation), [90, 0]);
  assert.deepEqual(arranged.fields().map((f) => [f.name, f.pageNumber]), [
    ["city", 1],
    ["name", 2],
  ]);
  assert.throws(() => doc.arrange([]), RangeError);
  assert.throws(() => doc.arrange([0, 0]), RangeError);
  const inserted = Document.fromBytes(doc.insertPages(3, [threePages()]));
  assert.equal(inserted.pageCount(), 6);
  assert.deepEqual(
    inserted.fields().map((f) => f.name),
    ["name", "name", "city", "name (2)", "name (2)", "city (2)"],
  );
  const merged = Document.fromBytes(mergeBytes([threePages(), threePages()], { flatten: false }));
  assert.equal(merged.fields().length, 6);
  assert.equal(Document.fromBytes(mergeBytes([threePages(), threePages()])).fields().length, 0);
});

test("what goes with a flattening another engine makes", () => {
  const legal = build([
    "<< /Type /Catalog /Pages 2 0 R >>",
    "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 612 1008] >>",
    "<< /Type /Page /Parent 2 0 R >>",
  ]);
  const doc = Document.fromBytes(legal);
  assert.equal(doc.ownPageBoxes(), 1);
  const marked = build([
    "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R] >> >>",
    "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Annots [4 0 R 5 0 R] >>",
    "<< /Type /Annot /Subtype /Widget /FT /Tx /T (name) /V (FIELDVALUE) /Rect [10 10 100 30] /F 2 >>",
    "<< /Type /Annot /Subtype /Redact /Rect [0 0 10 10] >>",
  ]);
  assert.equal(sealwax.hasRedactionMarks(marked), true);
  assert.equal(sealwax.hasRedactionMarks(new Uint8Array([1, 2])), true);
  const rebuilt = Document.fromBytes(Document.fromBytes(marked).rebuiltForRedaction());
  assert.equal(new TextDecoder().decode(rebuilt.save({ xref: "table" })).includes("FIELDVALUE"), false);
  const flattened = Document.fromBytes(marked);
  assert.equal(flattened.clearFlattenedForm(), 1);
  // Another tool took the comment 4 out of the page; the structure tree (5, 6) still ties it.
  const untied = Document.fromBytes(build([
    "<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 5 0 R /MarkInfo << /Marked true >> >>",
    "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >>",
    "<< /Type /Annot /Subtype /Text /Rect [0 0 10 10] /Contents (REMOVEDNOTE) /StructParent 0 >>",
    "<< /Type /StructTreeRoot /K [6 0 R] /ParentTree << /Nums [0 6 0 R] >> >>",
    "<< /Type /StructElem /S /Annot /P 5 0 R /K << /Type /OBJR /Obj 4 0 R >> >>",
  ]));
  assert.equal(new TextDecoder().decode(untied.save({ xref: "table" })).includes("REMOVEDNOTE"), true);
  assert.equal(untied.untieRemovedAnnotations(), 1);
  assert.equal(new TextDecoder().decode(untied.save({ xref: "table" })).includes("REMOVEDNOTE"), false);
});

test("pages render to canvas pixels, turned, and a cancelled rendering draws nothing", () => {
  const page = build([
    "<< /Type /Catalog /Pages 2 0 R >>",
    "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents 4 0 R >>",
    stream("1 0 0 rg 0 0 100 100 re f"),
  ]);
  const doc = Document.fromBytes(page);
  const image = doc.renderRgba(0, 1);
  assert.equal(image.width, 200);
  assert.equal(image.height, 100);
  assert.ok(image.pixels instanceof Uint8ClampedArray);
  assert.equal(image.pixels.length, 200 * 100 * 4);
  // Red on the left half, white on the right, opaque.
  assert.deepEqual([...image.pixels.slice(0, 4)], [255, 0, 0, 255]);
  assert.deepEqual([...image.pixels.slice(199 * 4, 200 * 4)], [255, 255, 255, 255]);
  const turned = doc.renderRgba(0, 1, { quarterTurns: 1 });
  assert.equal(turned.width, 100);
  assert.equal(turned.height, 200);
  const token = new Int32Array(new SharedArrayBuffer(4));
  Atomics.store(token, 0, 1);
  assert.equal(doc.renderRgba(0, 1, { cancel: token }), null);
  Atomics.store(token, 0, 0);
  assert.notEqual(doc.renderRgba(0, 1, { cancel: token }), null);
  assert.throws(() => doc.renderRgba(0, 1, { quarterTurns: 0.5 }), RangeError);
});

test("fields are created and a name taken is refused with its own error", () => {
  const flat = build([
    "<< /Type /Catalog /Pages 2 0 R >>",
    "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] >>",
  ]);
  const doc = Document.fromBytes(flat);
  doc.addField({ name: "name", kind: "text", pageIndex: 0, rect: [100, 100, 280, 120], required: true });
  doc.addField({ name: "agree", kind: "checkbox", pageIndex: 0, rect: [100, 150, 114, 164] });
  assert.throws(
    () => doc.addField({ name: "name", kind: "date", pageIndex: 0, rect: [10, 10, 100, 30] }),
    (error) => error instanceof sealwax.FieldNameTakenError && error instanceof PdfError,
  );
  assert.throws(() => doc.addField({ name: "x", kind: "radio", pageIndex: 0, rect: [0, 0, 1, 1] }), RangeError);
  doc.addField({ name: "sized", kind: "text", pageIndex: 0, rect: [100, 200, 280, 220], fontSize: 12 });
  assert.ok(new TextDecoder().decode(doc.save({ xref: "table" })).includes("/DA (/Helv 12 Tf 0 g)"));
  for (const fontSize of [0, 1001, Number.NaN, "12"]) {
    assert.throws(
      () => doc.addField({ name: "bad", kind: "text", pageIndex: 0, rect: [10, 10, 100, 30], fontSize }),
      RangeError,
    );
  }
  const reopened = Document.fromBytes(doc.save());
  assert.deepEqual(reopened.fields().map((f) => [f.name, f.kind, f.rect]), [
    ["name", "text", [100, 680, 280, 700]],
    ["agree", "checkbox", [100, 636, 114, 650]],
    ["sized", "text", [100, 580, 280, 600]],
  ]);
  assert.deepEqual(reopened.fields().map((f) => f.fontSize), [0, 0, 12]);
});

test("a text field says whether it is set a character a cell", () => {
  const field = (name, entries) =>
    `<< /Type /Annot /Subtype /Widget /P 3 0 R /T (${name}) /Rect [50 700 250 720] ${entries} >>`;
  // The Comb flag (1 << 24) counts with a maximum length, on a field that is not multiline (1 << 12).
  const doc = Document.fromBytes(build([
    "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R 5 0 R 6 0 R 7 0 R] >> >>",
    "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Annots [4 0 R 5 0 R 6 0 R 7 0 R] >>",
    field("sin", "/FT /Tx /Ff 16777216 /MaxLen 9"),
    field("plain", "/FT /Tx /MaxLen 9"),
    field("unbounded", "/FT /Tx /Ff 16777216"),
    field("lines", "/FT /Tx /Ff 16781312 /MaxLen 9"),
  ]));
  assert.deepEqual(doc.fields().map((f) => [f.name, f.comb, f.maxLength]), [
    ["sin", true, 9], ["plain", false, 9], ["unbounded", false, null], ["lines", false, 9],
  ]);
});

test("a document says how many of its signature fields are signed", () => {
  const widget = "/Type /Annot /Subtype /Widget /Rect [0 0 0 0] /P 3 0 R";
  const signed = build([
    "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R 5 0 R] /SigFlags 3 >> >>",
    "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] >>",
    `<< ${widget} /FT /Sig /T (empty) >>`,
    `<< ${widget} /FT /Sig /T (signed) /V 6 0 R >>`,
    "<< /Type /Sig /Filter /Adobe.PPKLite /SubFilter /adbe.pkcs7.detached /ByteRange [0 0 0 0] /Contents <00> >>",
  ]);
  const metadata = Document.fromBytes(signed).metadata();
  assert.equal(metadata.hasSignatures, true);
  assert.equal(metadata.signedSignatureFields, 1);
});

test("a document protected by its owner says what it allows", () => {
  const protectedByOwner = new Uint8Array(
    readFileSync(new URL("../../sealwax-core/tests/data/owner-protected.pdf", import.meta.url)),
  );
  const metadata = Document.fromBytes(protectedByOwner).metadata();
  assert.equal(metadata.encrypted, true);
  // Printing alone: neither of the two bits that allow filling a form.
  assert.deepEqual(metadata.permissions, { flags: -3900, revision: 4, fillForms: false });
});

test("a field is given another widget, on another page, one value for both", () => {
  const twoPages = build([
    "<< /Type /Catalog /Pages 2 0 R >>",
    "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] >>",
  ]);
  const doc = Document.fromBytes(twoPages);
  doc.addField({ name: "name", kind: "text", pageIndex: 0, rect: [20, 20, 180, 50], required: true });
  doc.addWidget("name", 1, [20, 20, 180, 50]);
  const built = Document.fromBytes(doc.save());
  assert.deepEqual(built.fields().map((f) => [f.name, f.pageNumber, f.required]), [["name", 1, true], ["name", 2, true]]);
  assert.equal(built.fillFields({ name: "Équipe" }).occurrences, 2);
  assert.throws(() => doc.addWidget("nobody", 1, [20, 20, 180, 50]), RangeError);
  assert.throws(() => doc.addWidget("name", 1, [20, 20]), RangeError);
});

test("the size of a field's text is set, read back, and refused for what takes none", () => {
  const flat = build([
    "<< /Type /Catalog /Pages 2 0 R >>",
    "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] >>",
  ]);
  const doc = Document.fromBytes(flat);
  doc.addField({ name: "fitted", kind: "text", pageIndex: 0, rect: [20, 20, 180, 50] });
  doc.addField({ name: "agree", kind: "checkbox", pageIndex: 0, rect: [20, 80, 34, 94] });
  doc.setFieldFontSize("fitted", 9);
  assert.deepEqual(doc.fields().map((f) => [f.name, f.fontSize]), [["fitted", 9], ["agree", 0]]);
  assert.equal(doc.fillFields({ fitted: "Neuf points" }).occurrences, 1);
  const saved = doc.save({ xref: "table" });
  assert.ok(new TextDecoder().decode(saved).includes("/DA (/Helv 9 Tf 0 g)"));
  for (const [name, size] of [["agree", 9], ["nobody", 9], ["fitted", 0.5], ["fitted", 1001], ["fitted", Number.NaN]]) {
    assert.throws(() => doc.setFieldFontSize(name, size), RangeError);
  }
  assert.deepEqual(doc.save({ xref: "table" }), saved);
  doc.setFieldFontSize("fitted", 0);
  assert.equal(doc.fields()[0].fontSize, 0);
});

test("signature fields named so go with their certification, and the save leaves them behind", () => {
  const signed = build([
    "<< /Type /Catalog /Pages 2 0 R /AcroForm 4 0 R /Perms << /DocMDP 6 0 R >> >>",
    "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Annots [5 0 R] >>",
    "<< /Fields [5 0 R] /SigFlags 3 >>",
    "<< /Type /Annot /Subtype /Widget /FT /Sig /T (Seal_1) /V 6 0 R /Rect [0 0 0 0] /P 3 0 R >>",
    "<< /Type /Sig /Filter /Adobe.PPKLite /ByteRange [0 10 20 30] /Contents (OLD-SIGNATURE) >>",
  ]);
  const doc = Document.fromBytes(signed);
  assert.equal(doc.removeSignatures("Visa"), 0);
  assert.equal(doc.removeSignatures("Seal_"), 1);
  assert.deepEqual(doc.fields(), []);
  assert.throws(() => doc.saveIncremental(), PdfError);
  const saved = new TextDecoder().decode(doc.save({ xref: "table" }));
  assert.ok(!saved.includes("OLD-SIGNATURE") && !saved.includes("/DocMDP") && !saved.includes("/SigFlags"));
  assert.equal(doc.removeSignatures(""), 0);
});

test("an existing page accepts a fitted or stretched image within its pixel budget", () => {
  const png = new Uint8Array(readFileSync(new URL("../../sealwax-annots/tests/data/photo-12x10-alpha.png", import.meta.url)));
  const pdf = build([
    "<< /Type /Catalog /Pages 2 0 R >>",
    "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >>",
  ]);
  const doc = Document.fromBytes(pdf);
  doc.insertImage(0, [10, 20, 130, 140], png);
  doc.insertImage(0, [10, 20, 130, 140], png, false);
  const images = Document.fromBytes(doc.save()).images(0);
  assert.deepEqual(images.map((i) => i.bbox), [[10, 30, 130, 130], [10, 20, 130, 140]]);
  assert.ok(images.every((i) => i.masked));
  assert.throws(() => doc.insertImage(0, [1, 2, 3], png), RangeError);
  const limited = Document.fromBytes(pdf, { limits: { maxImagePixels: 119 } });
  assert.throws(() => limited.insertImage(0, [0, 0, 40, 30], png), PdfLimitError);
  assert.deepEqual(limited.images(0), []);
});

test("photos become pages, those that cannot be read are named", () => {
  const data = new URL("../../sealwax-annots/tests/data/", import.meta.url);
  const jpeg = new Uint8Array(readFileSync(new URL("photo-40x20-exif6.jpg", data)));
  const png = new Uint8Array(readFileSync(new URL("photo-12x10-alpha.png", data)));
  const { pdf, unreadable, added } = sealwax.photosToPdf([jpeg, new Uint8Array([1, 2]), png]);
  assert.deepEqual([added, unreadable], [2, [1]]);
  const doc = Document.fromBytes(pdf);
  assert.deepEqual(doc.geometry().map((page) => page.rotation), [90, 0]);
  assert.deepEqual(doc.addPhotoPages([png]), { added: 1, unreadable: [] });
  assert.throws(() => sealwax.photosToPdf([new Uint8Array([1])]), RangeError);
  assert.throws(() => sealwax.photosToPdf(["text"]), RangeError);
});

test("annotations are made with their appearance, and bad ones refused", () => {
  const blank = build([
    "<< /Type /Catalog /Pages 2 0 R >>",
    "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] >>",
  ]);
  const doc = Document.fromBytes(blank);
  doc.addAnnotation({ pageIndex: 0, kind: "circle", rect: [10, 10, 90, 90], fill: [0, 0, 1], width: 0 });
  doc.addAnnotation({ pageIndex: 0, kind: "ink", strokes: [[[110, 50], [190, 50]]], color: [0, 1, 0], width: 6 });
  doc.addAnnotation({ pageIndex: 0, kind: "freetext", rect: [110, 70, 190, 95], text: "Note" });
  assert.throws(() => doc.addAnnotation({ pageIndex: 0, kind: "highlight", quads: [[1, 2, 3]] }), RangeError);
  assert.throws(() => doc.addAnnotation({ pageIndex: 3, kind: "square", rect: [0, 0, 1, 1] }), RangeError);
  const image = Document.fromBytes(doc.save()).renderRgba(0, 1);
  const at = (x, y) => [...image.pixels.slice(4 * (y * image.width + x), 4 * (y * image.width + x) + 3)];
  assert.deepEqual(at(50, 50), [0, 0, 255]);
  assert.deepEqual(at(150, 50), [0, 255, 0]);
});

test("redaction marks are applied and areas redacted", () => {
  const marked = build([
    "<< /Type /Catalog /Pages 2 0 R >>",
    "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> /Annots [6 0 R] >>",
    stream("BT /F1 12 Tf 72 700 Td (Hello secret world) Tj ET"),
    "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
    "<< /Type /Annot /Subtype /Redact /Rect [104 690 134 715] /IC [0 0 0] >>",
  ]);
  const doc = Document.fromBytes(marked);
  const applied = doc.applyRedactions();
  assert.equal(applied.marks, 1);
  assert.equal(applied.redacted.glyphs, 6);
  // An incremental save would keep the bytes it was opened from, and what was taken out.
  assert.throws(() => doc.saveIncremental());
  const rebuilt = Document.fromBytes(doc.rebuiltForRedaction());
  assert.equal(new TextDecoder().decode(rebuilt.save({ xref: "table" })).includes("secret"), false);
  assert.deepEqual(rebuilt.redact(0, [[60, 690, 80, 715]], { images: "keep" }).glyphs, 1);
  assert.throws(() => rebuilt.redact(0, [[1, 2]]), RangeError);
});

test("a page is read line by line as a reader sees it", () => {
  const page = build([
    "<< /Type /Catalog /Pages 2 0 R >>",
    "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>",
    stream(
      "BT /F1 10 Tf 1 0 0 1 50 700 Tm (Dossier client) Tj 1 0 0 1 400 700 Tm (7 ans) Tj " +
        "1 0 0 1 50 684 Tm (le 1) Tj 4.8 Ts (er) Tj 0 Ts ( janvier) Tj ET",
    ),
    "<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>",
  ]);
  const doc = Document.fromBytes(page);
  const texts = (lines) => lines.map((line) => line.words.map((word) => word.text).join(" "));
  const [block] = doc.textBlocks(0);
  assert.deepEqual(texts(block.lines), ["Dossier client", "7 ans", "le 1er janvier"]);
  const lines = doc.textLines(0, false);
  assert.deepEqual(texts(lines), ["Dossier client 7 ans", "le 1er janvier"]);
  assert.deepEqual(lines[0].direction, [1, 0]);
  assert.deepEqual(lines[0].words, [...block.lines[0].words, ...block.lines[1].words]);
  assert.equal(lines[0].bbox[2], block.lines[1].bbox[2]);
  assert.equal(doc.search(0, "1er janvier").length, 1);
  assert.throws(() => doc.textLines(1), RangeError);
});

test("a page's lines, boxes and glyphs are read, each shape with how it is painted", () => {
  const page = build([
    "<< /Type /Catalog /Pages 2 0 R >>",
    "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> " +
      "/Annots [6 0 R] >>",
    stream(
      "100 600 200 20 re S 100 560 200 1.5 re f 100 500 20 20 re B 100 400 m 300 400 l S " +
        "q 0.866025 0.5 -0.5 0.866025 400 100 cm 0 0 10 20 re S Q " +
        "BT /F1 12 Tf 100 700 Td (Name:) Tj ET",
    ),
    "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
    "<< /Type /Annot /Subtype /Square /Rect [10 10 50 50] /AP << /N 7 0 R >> >>",
    "<< /Type /XObject /Subtype /Form /BBox [10 10 50 50] /Length 18 >>\nstream\n10 10 40 40 re S\nendstream",
  ]);
  const doc = Document.fromBytes(page);
  const found = doc.drawings(0);
  assert.deepEqual(found.rectangles, [
    { filled: false, stroked: true, box: [100, 600, 300, 620] },
    { filled: true, stroked: false, box: [100, 560, 300, 561.5] },
    { filled: true, stroked: true, box: [100, 500, 120, 520] },
  ]);
  assert.equal(found.lines.length, 1);
  const [line] = found.lines;
  assert.deepEqual([line.from, line.to, line.stroked, line.filled], [[100, 400], [300, 400], true, false]);
  assert.equal(typeof line.subpath, "number");
  assert.equal(found.quads.length, 1);
  assert.equal(found.quads[0].corners.length, 4);
  assert.equal(found.quads[0].stroked, true);
  // The annotation's appearance, when asked for.
  assert.equal(doc.drawings(0, true).rectangles.length, 4);

  const glyphs = doc.glyphs(0);
  assert.equal(glyphs.map((g) => g.text).join(""), "Name:");
  const [first] = glyphs;
  assert.deepEqual(first.origin, [100, 700]);
  assert.equal(first.font, "Helvetica");
  assert.equal(first.size, 12);
  assert.deepEqual(first.direction, [1, 0]);
  assert.equal(first.bbox.length, 4);
  assert.equal(first.annotation, false);
  assert.equal(first.actualText, null);
  const [word] = doc.words(0);
  assert.equal(word.text, "Name:");
  assert.deepEqual([word.block, word.line, word.word], [0, 0, 0]);
  const [block] = doc.textBlocks(0);
  assert.deepEqual(block.lines[0].words, [word]);
  assert.deepEqual(block.lines[0].direction, [1, 0]);
  const [[quad]] = doc.search(0, "AME");
  assert.equal(quad.length, 4);
  assert.ok(word.bbox[0] < quad[0][0] && quad[1][0] < word.bbox[2]);
  assert.ok(quad[0][1] > quad[2][1]);
  assert.deepEqual(doc.search(0, "missing"), []);
  assert.throws(() => doc.words(1), RangeError);
  assert.throws(() => doc.textBlocks(1), RangeError);
  assert.throws(() => doc.search(1, "N"), RangeError);
  assert.throws(() => doc.glyphs(1), RangeError);
  assert.throws(() => doc.drawings(1), RangeError);
});

test("pages turn in place, the outline kept", () => {
  const outlined = build([
    "<< /Type /Catalog /Pages 2 0 R /Outlines 5 0 R >>",
    "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 600 800] >>",
    "<< /Type /Page /Parent 2 0 R >>",
    "<< /Type /Page /Parent 2 0 R >>",
    "<< /Type /Outlines /First 6 0 R /Last 6 0 R /Count 1 >>",
    "<< /Title (Chapter) /Parent 5 0 R /Dest [3 0 R /Fit] >>",
  ]);
  const doc = Document.fromBytes(outlined);
  doc.rotatePages([[1, 1], [1, 1], [0, -1]]);
  assert.deepEqual(doc.geometry().map((page) => page.rotation), [270, 180]);
  const saved = Document.fromBytes(doc.save());
  assert.deepEqual(saved.geometry().map((page) => page.rotation), [270, 180]);
  assert.equal(saved.outline()[0].title, "Chapter");
  assert.throws(() => doc.rotatePages([[2, 1]]), RangeError);
});

test("files are embedded, listed and read back", () => {
  const doc = Document.fromBytes(build([
    "<< /Type /Catalog /Pages 2 0 R >>",
    "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] >>",
  ]));
  doc.addAttachment("facture.xml", new TextEncoder().encode("<invoice/>"), { relationship: "Alternative" });
  const saved = Document.fromBytes(doc.save());
  const [file] = saved.attachments();
  assert.deepEqual(
    [file.name, file.mimeType, file.relationship, file.size, file.pageNumber],
    ["facture.xml", "text/xml", "Alternative", 10, null],
  );
  assert.equal(new TextDecoder().decode(saved.attachmentData(0)), "<invoice/>");
  assert.throws(() => doc.addAttachment("facture.xml", new Uint8Array([1])), RangeError);
  assert.throws(() => saved.attachmentData(1), RangeError);
});

test("images are listed and extracted", () => {
  const doc = Document.fromBytes(build([
    "<< /Type /Catalog /Pages 2 0 R >>",
    "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Contents 4 0 R /Resources << /XObject << /P 5 0 R >> >> >>",
    stream("q 20 0 0 10 300 300 cm /P Do Q"),
    "<< /Type /XObject /Subtype /Image /Width 2 /Height 1 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /ASCIIHexDecode /Length 13 >>\nstream\nFF000000FF00>\nendstream",
  ]));
  const [image] = doc.images(0);
  assert.deepEqual(
    [image.xref, image.bbox, image.filters, image.colorSpace, image.masked],
    [5, [300, 300, 320, 310], ["ASCIIHexDecode"], "DeviceRGB", false],
  );
  const extracted = doc.extractImage(0, 0);
  assert.equal(extracted.ext, "png");
  assert.deepEqual([...extracted.image.slice(1, 4)], [0x50, 0x4e, 0x47]);
  assert.throws(() => doc.extractImage(0, 1), RangeError);
});

test("links say where they lead, and pages their labels", () => {
  const doc = Document.fromBytes(build([
    "<< /Type /Catalog /Pages 2 0 R /PageLabels << /Nums [0 << /S /r >> 1 << /S /D /P (A-) >>] >> >>",
    "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Annots [5 0 R 6 0 R] >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] >>",
    "<< /Type /Annot /Subtype /Link /Rect [10 20 110 40] /Dest [4 0 R /Fit] >>",
    "<< /Type /Annot /Subtype /Link /Rect [10 50 110 70] /A << /S /URI /URI (https://example.org) >> >>",
  ]));
  assert.deepEqual(doc.links(0), [
    { rect: [10, 20, 110, 40], kind: "page", pageNumber: 2 },
    { rect: [10, 50, 110, 70], kind: "uri", uri: "https://example.org" },
  ]);
  assert.deepEqual(doc.links(1), []);
  assert.deepEqual(doc.pageLabels(), ["i", "A-1"]);
  assert.throws(() => doc.links(2), RangeError);
});

test("a document filled keeps the encryption it came with, when asked", () => {
  const issued = (name) => {
    const url = new URL(`../../sealwax-core/tests/data/${name}.pdf`, import.meta.url);
    return Document.fromBytes(new Uint8Array(readFileSync(url)));
  };
  for (const name of ["encrypted-rc4-40", "encrypted-rc4-128", "owner-protected", "encrypted-aes-256"]) {
    const doc = issued(name);
    const { encryption, permissions } = doc.metadata();
    doc.addField({ name: "name", kind: "text", pageIndex: 0, rect: [10, 10, 200, 30] });
    doc.fillFields({ name: "Été" });
    for (const xref of ["stream", "table"]) {
      const kept = Document.fromBytes(doc.save({ xref, encryption: "keep" }));
      assert.equal(kept.metadata().encryption, encryption);
      assert.deepEqual(kept.metadata().permissions, permissions);
      assert.deepEqual(kept.fieldValues(), { name: ["Été"] });
    }
    assert.equal(Document.fromBytes(doc.save()).metadata().encryption, null);
  }
  // Each save draws its own vectors.
  const doc = issued("encrypted-aes-256");
  assert.notDeepEqual(doc.save({ encryption: "keep" }), doc.save({ encryption: "keep" }));
  assert.throws(() => doc.save({ encryption: "aes-256" }), RangeError);
  const plain = Document.fromBytes(form());
  assert.deepEqual(plain.save({ encryption: "keep" }), plain.save());
});

test("an encrypted document is refused when asked, its sources too", () => {
  const protectedPdf = new Uint8Array(
    readFileSync(new URL("../../sealwax-core/tests/data/owner-protected.pdf", import.meta.url)),
  );
  // Opened by default, its user password empty.
  assert.equal(Document.fromBytes(protectedPdf).pageCount(), 1);
  const refused = (error) => error instanceof sealwax.PdfEncryptedError && error instanceof PdfReadError;
  assert.throws(() => Document.fromBytes(protectedPdf, { refuseEncrypted: true }), refused);
  assert.throws(() => mergeBytes([protectedPdf], { refuseEncrypted: true }), refused);
  const plain = Document.fromBytes(Document.fromBytes(protectedPdf).save());
  assert.throws(() => plain.insertPages(0, [protectedPdf], { refuseEncrypted: true }), refused);
  assert.equal(Document.fromBytes(plain.insertPages(0, [protectedPdf])).pageCount(), 2);
});

/** The XFDF a signing page exports, its `<add>` holding `marks`. */
function exported(marks) {
  return (
    '<?xml version="1.0" encoding="UTF-8" ?><xfdf xmlns="http://ns.adobe.com/xfdf/" xml:space="preserve">' +
    `<fields /><add>${marks.join("")}</add><modify /><delete /></xfdf>`
  );
}

test("a signing page's XFDF is applied, one per field, and names the pages to render again", () => {
  // A black picture: a black page rendered small.
  const black = Document.fromBytes(
    build([
      "<< /Type /Catalog /Pages 2 0 R >>",
      "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
      "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 60 20] /Contents 4 0 R >>",
      stream("0 0 0 rg 0 0 60 20 re f"),
    ]),
  ).renderPng(0, 1);
  const picture = `data:image/png;base64,${Buffer.from(black).toString("base64")}`;
  const stamp = (page, rect) =>
    `<stamp page="${page}" rect="${rect}" flags="print,readonly,locked" name="s${page}"><imagedata>${picture}</imagedata></stamp>`;
  const text =
    '<freetext page="0" rect="100,600,300,630" flags="print,readonly,locked" width="0" TextColor="#000000" FontSize="16">' +
    "<contents>Sample Été</contents><defaultappearance>0 0 0 rg /Helvetica 16 Tf</defaultappearance></freetext>";
  const doc = Document.fromBytes(
    build([
      "<< /Type /Catalog /Pages 2 0 R >>",
      "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
      "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>",
      "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Rotate 90 >>",
    ]),
  );
  const blank = doc.renderRgba(1, 0.5).pixels;
  const first = doc.applyXfdf(exported([text]));
  assert.deepEqual(first.pages, [0]);
  assert.equal(first.texts, 1);
  assert.equal(first.charactersReplaced, 0);
  assert.notEqual(first.flattened, null);
  const second = doc.applyXfdf(exported([stamp(1, "100,100,160,120")]), { flatten: false });
  assert.deepEqual(second.pages, [1]);
  assert.equal(second.pictures, 1);
  assert.equal(second.flattened, null);
  // Page 1, turned, now shows the picture.
  const drawn = doc.renderRgba(1, 0.5).pixels;
  assert.equal(drawn.length, blank.length);
  assert.ok(drawn.some((value, index) => value !== blank[index]));
  assert.equal(Document.fromBytes(doc.save()).pageCount(), 2);
});

test("applying an XFDF can take the document's own annotations out, and a refused one changes nothing", () => {
  const doc = Document.fromBytes(form());
  const applied = doc.applyXfdf(exported([]), { removeAnnotations: true });
  assert.equal(applied.annotationsRemoved, 2);
  assert.deepEqual(applied.pages, [0]);
  assert.equal(doc.fields().length, 0);
  const untouched = Document.fromBytes(form());
  assert.throws(
    () => untouched.applyXfdf(exported(['<ink page="0" rect="1,1,2,2" />']), { removeAnnotations: true }),
    (error) => error instanceof sealwax.XfdfError && error instanceof PdfError,
  );
  assert.equal(untouched.isModified(), false);
  assert.equal(untouched.fields().length, 2);
});

test("a part of a page renders alone, within the page", () => {
  const doc = Document.fromBytes(form());
  const whole = doc.renderRgba(0, 2, { quarterTurns: 1 });
  const part = doc.renderRgba(0, 2, { quarterTurns: 1, clip: { x: 300, y: 100, width: 50, height: 40 } });
  assert.equal(part.width, 50);
  assert.equal(part.height, 40);
  let largest = 0;
  for (let row = 0; row < 40; row++) {
    for (let i = 0; i < 50 * 4; i++) {
      const a = whole.pixels[((100 + row) * whole.width + 300) * 4 + i];
      largest = Math.max(largest, Math.abs(a - part.pixels[row * 50 * 4 + i]));
    }
  }
  assert.ok(largest <= 2, `${largest}`);
  assert.throws(
    () => doc.renderRgba(0, 2, { clip: { x: whole.height, y: 0, width: 1, height: 1 } }),
    RangeError,
  );
  assert.throws(() => doc.renderPng(0, 2, { clip: { x: 0, y: 0, width: 1.5, height: 1 } }), RangeError);
});

test("the XFDF of a signed field is written as applyXfdf reads it", () => {
  const png = Document.fromBytes(
    build([
      "<< /Type /Catalog /Pages 2 0 R >>",
      "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
      "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 60 20] /Contents 4 0 R >>",
      stream("0 0 0 rg 0 0 60 20 re f"),
    ]),
  ).renderPng(0, 1);
  const marks = [
    { kind: "stamp", pageIndex: 0, rect: [100, 560, 120, 620], rotation: 90, name: "a1", png, customData: { fieldId: "f-1" } },
    { kind: "freetext", pageIndex: 0, rect: [300, 400, 325, 520], rotation: 90, name: "t1", text: "Łódka", align: "center" },
  ];
  const xfdf = sealwax.xfdfFor(marks, { deleted: [[0, "placeholder-1"]] });
  assert.equal(xfdf.split("<add>").length, 2);
  const doc = Document.fromBytes(
    build([
      "<< /Type /Catalog /Pages 2 0 R >>",
      "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
      "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Rotate 90 >>",
    ]),
  );
  const applied = doc.applyXfdf(xfdf);
  assert.deepEqual([applied.pictures, applied.texts, applied.deletionsIgnored], [1, 1, 1]);
  assert.throws(() => sealwax.xfdfFor([{ ...marks[0], rotation: 45 }]), sealwax.XfdfError);
  assert.throws(() => sealwax.xfdfFor([{ ...marks[0], png: new Uint8Array([1, 2, 3]) }]), sealwax.XfdfError);
  assert.throws(() => sealwax.xfdfFor([{ kind: "stamp", pageIndex: 0 }]), RangeError);
});

test("a font that is no TrueType program is refused before anything changes", () => {
  const xfdf = sealwax.xfdfFor([
    { kind: "freetext", pageIndex: 0, rect: [100, 600, 300, 630], name: "t1", text: "Łódka", font: "Caveat" },
  ]);
  const doc = Document.fromBytes(form());
  assert.throws(() => doc.applyXfdf(xfdf, { fonts: { Caveat: new Uint8Array([1, 2, 3]) } }), RangeError);
  assert.throws(() => doc.applyXfdf(xfdf, { defaultFont: "Arial" }), RangeError);
  assert.equal(doc.isModified(), false);
  assert.equal(doc.applyXfdf(xfdf).charactersReplaced, 1);
});

test("a font subsetting error leaves open documents usable", () => {
  const font = readFileSync(new URL("../../sealwax-compose/tests/data/boxes-cff.otf", import.meta.url));
  const incomplete = Buffer.from(font);
  // Keep the outlines and metrics intact, but truncate the name table to its version field.
  const nameRecord = incomplete.indexOf("name", 12, "ascii");
  assert.ok(nameRecord >= 12 && (nameRecord - 12) % 16 === 0);
  incomplete.writeUInt32BE(2, nameRecord + 12);

  const xfdf = sealwax.xfdfFor([
    { kind: "freetext", pageIndex: 0, rect: [100, 600, 300, 630], name: "t1", text: "Hi!" },
  ]);
  const doc = Document.fromBytes(form());
  const other = Document.fromBytes(form());
  const fields = doc.fields();
  assert.throws(() => doc.applyXfdf(xfdf, { defaultFont: incomplete }), RangeError);
  assert.equal(sealwax.isCrashed(), false);
  assert.equal(doc.isModified(), false);
  assert.deepEqual(doc.fields(), fields);
  assert.equal(other.pageCount(), 1);
  const applied = doc.applyXfdf(xfdf, { defaultFont: font });
  assert.equal(applied.texts, 1);
  assert.equal(applied.charactersReplaced, 0);
});

test("a font the subsetter would panic on is refused and open documents stay usable", () => {
  // 256 glyphs, each with its own font dictionary: cutting them all overflows subsetter 0.2.6.
  const font = readFileSync(new URL("../../sealwax-compose/tests/data/font-dicts.otf", import.meta.url));
  const text = String.fromCodePoint(...Array.from({ length: 256 }, (_, i) => 0x100 + i));
  const xfdf = sealwax.xfdfFor([
    { kind: "freetext", pageIndex: 0, rect: [100, 600, 300, 630], name: "t1", text },
  ]);
  const doc = Document.fromBytes(form());
  const other = Document.fromBytes(form());
  assert.throws(() => doc.applyXfdf(xfdf, { defaultFont: font }), RangeError);
  assert.equal(sealwax.isCrashed(), false);
  assert.equal(doc.isModified(), false);
  assert.equal(other.pageCount(), 1);
});

test("a drawn signature is written and drawn", () => {
  const xfdf = sealwax.xfdfFor([
    { kind: "ink", pageIndex: 0, name: "i1", strokes: [[[100, 600], [120, 630], [150, 615]], [[160, 605]]], width: 1.5 },
  ]);
  const doc = Document.fromBytes(form());
  const applied = doc.applyXfdf(xfdf, { flatten: false });
  assert.deepEqual([applied.inks, applied.pictures, applied.texts], [1, 0, 0]);
  assert.deepEqual(applied.pages, [0]);
  assert.throws(() => sealwax.xfdfFor([{ kind: "ink", pageIndex: 0, name: "i1", strokes: [[[1, 2, 3]]] }]), RangeError);
  assert.throws(() => sealwax.xfdfFor([{ kind: "ink", pageIndex: 0, name: "i1", strokes: [[]] }]), sealwax.XfdfError);
});

// Last: a panic stops the module, and reset() makes another.
test("after a panic every call throws until reset(), and older documents stay refused", async () => {
  const bytes = build([
    "<< /Type /Catalog /Pages 2 0 R >>",
    "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] >>",
  ]);
  const before = Document.fromBytes(bytes);
  assert.equal(sealwax.isCrashed(), false);
  assert.throws(() => sealwax.__panicForTests(), sealwax.SealwaxCrashedError);
  assert.equal(sealwax.isCrashed(), true);
  assert.throws(() => before.pageCount(), sealwax.SealwaxCrashedError);
  assert.throws(() => Document.fromBytes(bytes), sealwax.SealwaxCrashedError);
  await sealwax.reset({ module_or_path: readFileSync(new URL("sealwax_bg.wasm", pkg)) });
  assert.equal(sealwax.isCrashed(), false);
  assert.equal(Document.fromBytes(bytes).pageCount(), 1);
  // A document of the stopped module means nothing in the new one.
  assert.throws(() => before.pageCount(), sealwax.SealwaxCrashedError);
  assert.throws(() => before.free(), sealwax.SealwaxCrashedError);
});
