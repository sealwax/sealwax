//! The TypeScript declarations of what the package's functions take and return.

use wasm_bindgen::prelude::*;

#[wasm_bindgen(typescript_custom_section)]
const TYPES: &str = r#"
/** What processing a document may spend, and for how long; a bound left out keeps its default,
 * calibrated on real documents. `timeoutMs` counts from the call that opens the document, or from
 * the call of a function given bytes. `unbounded` lifts every bound but the timeout: for
 * documents the caller produced itself. */
export interface Limits {
  timeoutMs?: number;
  unbounded?: boolean;
  maxOperators?: number;
  maxShownBytes?: number;
  maxPageCost?: number;
  maxImagePixels?: number;
  maxMeshBytes?: number;
  maxCodeRange?: number;
  maxStreamBytes?: number;
  minDashPeriod?: number;
  maxAnnotations?: number;
  maxRenderPixels?: number;
  maxRenderBytes?: number;
}

export interface OpenOptions {
  password?: string;
  /**
   * Refuse an encrypted document (a `PdfEncryptedError`), even one that opens without a
   * password: sealwax saves documents unencrypted, so a copy would lose its protection.
   */
  refuseEncrypted?: boolean;
  /** The page count the caller accepts, [least, most]: another is refused. */
  pageCount?: [number, number];
  limits?: Limits;
}

export interface SaveOptions {
  /** "stream" (cross-reference stream and object streams, the default) or "table". */
  xref?: "stream" | "table";
  /**
   * "keep": saved with the encryption the document came with, its passwords and what its issuer
   * allows unchanged; one that was not encrypted is saved so. A `PdfEncryptionNotKeptError` when
   * the document asks for a password to open, or is not encrypted, all of it, with RC4, AES-128 or
   * AES-256. Left out, the document is saved without encryption.
   */
  encryption?: "keep";
}

/** x1, y1, x2, y2 in the page's default user space (points, y up). */
export type Box = [number, number, number, number];

export interface PageGeometry {
  /** From 1. */
  pageNumber: number;
  /** Clipped to the media box. */
  cropBox: Box;
  mediaBox: Box;
  rotation: 0 | 90 | 180 | 270;
  userUnit: number;
}

export interface Field {
  /** The full name: the partial names from the top, joined by periods. */
  name: string;
  /** `/TU`. */
  label: string | null;
  kind: "text" | "checkbox" | "radio" | "push_button" | "combo_box" | "list_box" | "signature" | "other";
  /** From 1. */
  pageNumber: number;
  rect: Box;
  cropBox: Box;
  /** Text, several selections, or null. */
  value: string | string[] | null;
  /** A button's `/AS`, its bytes. */
  state: Uint8Array | null;
  required: boolean;
  readOnly: boolean;
  maxLength: number | null;
  /** A text field set in as many cells as its maximum length, a character a cell. */
  comb: boolean;
  /** A combo box that takes text typed beside its options. */
  editable: boolean;
  /** Text, or [export, display] pairs. */
  choices: (string | [string, string])[];
  /** The names of a button's appearances, their bytes as the document spells them. */
  buttonStates: Uint8Array[];
  buttonCaption: string | null;
  /**
   * The size of its text in points, as its `/DA`, its parents' or the form's sets it; 0 when a
   * viewer fits the text to the widget, or nothing sets one.
   */
  fontSize: number;
}

export interface Written {
  value: string;
  /** The value the field held before; a button's state, "Off" when it had none. */
  previous: string;
}

export interface Filled {
  /** The occurrences written: widgets of a field named. */
  occurrences: number;
  /** Characters the appearance's font lacks, drawn as "?" (the value keeps them). */
  charactersReplaced: number;
  /**
   * The names not written, each field left as it was: no field of that name on the pages, a
   * signature or push button, a button given a state none of its widgets has, and with `strict`
   * a value the field does not allow.
   */
  refused: string[];
  /** With `keepFilled`, the fields left as they were because they held another value. */
  kept: string[];
  /** Each field written, by name. */
  written: Record<string, Written>;
}

export interface NewAnnotation {
  pageIndex: number;
  kind:
    | "ink"
    | "highlight"
    | "underline"
    | "strikeout"
    | "squiggly"
    | "square"
    | "circle"
    | "line"
    | "polygon"
    | "polyline"
    | "freetext";
  /** Ink: lists of [x, y] points. */
  strokes?: [number, number][][];
  /** Text markup: per line top-left, top-right, bottom-left, bottom-right, eight numbers. */
  quads?: number[][];
  /** A line's two ends, a polygon's or polyline's points. */
  points?: [number, number][];
  /** A square, circle or free text: [x1, y1, x2, y2]. */
  rect?: Box;
  text?: string;
  size?: number;
  /** [r, g, b] from 0 to 1. */
  color?: [number, number, number];
  fill?: [number, number, number];
  width?: number;
  opacity?: number;
  author?: string;
  contents?: string;
}

export interface RedactOptions {
  /** What becomes of an image under an area: its pixels there blanked (the default), the whole image taken out, or kept. */
  images?: "pixels" | "remove" | "keep";
  /** Which paths painted over an area go: touched even in part (the default), covered whole, or none. */
  paths?: "touched" | "covered" | "keep";
}

export interface Redacted {
  glyphs: number;
  operators: number;
  forms: number;
  stringsUnread: number;
  images: number;
  imagesRemoved: number;
  paths: number;
  /** The `/ActualText`, `/Alt` and `/E` taken off what lost content. */
  replacementTexts: number;
}

export interface AppliedRedactions {
  marks: number;
  pages: number;
  linksRemoved: number;
  redacted: Redacted;
}

export interface TemplateContent {
  pages: number;
  /** The fields, each name once. */
  fields: number;
  /** The annotations a person added over the pages. */
  annotations: number;
}

export interface Flattened {
  painted: number;
  drawn: number;
  linksKept: number;
  /** Annotations taken out, by subtype. */
  dropped: Record<string, number>;
  charactersReplaced: number;
}

/** A field signed with a picture (signature, initials, date, check box), to write as XFDF. */
export interface SignedStamp {
  kind: "stamp";
  pageIndex: number;
  /** In PDF user space, the page unrotated, y upward. */
  rect: Box;
  /** The page's rotation, for a picture upright on a turned page: 0 unless said otherwise. */
  rotation?: 0 | 90 | 180 | 270;
  /** The annotation's id. */
  name: string;
  png: Uint8Array;
  /** `fieldId` names the field it fills. */
  customData?: Record<string, string>;
}

/** A text field signed, to write as XFDF. */
export interface SignedText {
  kind: "freetext";
  pageIndex: number;
  rect: Box;
  rotation?: 0 | 90 | 180 | 270;
  name: string;
  text: string;
  /** In points: 12 unless said otherwise. */
  size?: number;
  /** [r, g, b] from 0 to 1: black unless said otherwise. */
  color?: [number, number, number];
  align?: "left" | "center" | "right";
  verticalAlign?: "top" | "center" | "bottom";
  /** "Helvetica" unless said otherwise. */
  font?: string;
  customData?: Record<string, string>;
}

/** A field signed with a drawing (a signature drawn by hand), to write as XFDF. */
export interface SignedInk {
  kind: "ink";
  pageIndex: number;
  /** Each stroke's points, [x, y] in PDF user space. */
  strokes: [number, number][][];
  /** [r, g, b] from 0 to 1: black unless said otherwise. */
  color?: [number, number, number];
  /** In points: 1 unless said otherwise. */
  width?: number;
  name: string;
  customData?: Record<string, string>;
}

export type SignedMark = SignedStamp | SignedText | SignedInk;

/** How `applyXfdf` treats what the document already has. */
export interface ApplyXfdfOptions {
  /** Flatten the document's annotations (links but) and form into the pages first, as the
   * final PDF is made: true unless said otherwise. */
  flatten?: boolean;
  /** Take the document's annotations (links but) and form out first, nothing of them painted:
   * the pages show their content and the XFDF alone. */
  removeAnnotations?: boolean;
  /** TrueType or OpenType programs for the free texts, by the font the XFDF names (`{ Caveat: bytes }`),
   * embedded: each character the font has drawn as it is. */
  fonts?: Record<string, Uint8Array>;
  /** The TrueType or OpenType program for the free texts whose font has none of its own; without it,
   * Helvetica (the characters WinAnsiEncoding lacks drawn as `?`). */
  defaultFont?: Uint8Array;
}

/** What `applyXfdf` did. */
export interface Applied {
  pictures: number;
  texts: number;
  /** Drawings (`<ink>`: signatures drawn by hand) drawn. */
  inks: number;
  /** Characters of the texts WinAnsiEncoding does not have, drawn as `?`. */
  charactersReplaced: number;
  /** Deletions read and, by design, not applied. */
  deletionsIgnored: number;
  /** The document's own annotations taken out (`removeAnnotations`). */
  annotationsRemoved: number;
  /** The pages that changed, from 0 and in order: render these again, and only these. */
  pages: number[];
  /** What flattening did, when it ran. */
  flattened: Flattened | null;
}

export interface Metadata {
  version: string;
  encrypted: boolean;
  /** How, as PyMuPDF describes it ("Standard V5 R6 256-bit AES"); null when not encrypted. */
  encryption: string | null;
  /**
   * What the issuer allows who opens the document without the owner's password. `flags` is the
   * `/P` integer, signed, a bit a permission (4 print, 8 modify, 16 copy, 32 annotate and fill
   * forms, and from revision 3, 256 fill forms though 32 is clear, 512 extract for accessibility,
   * 1024 assemble, 2048 print in high quality); `revision` is `/R`; `fillForms` says whether
   * filling its form is allowed. null when the document is not encrypted, and when its
   * `/Encrypt` dictionary or its `/P` does not read: see `encrypted`.
   */
  permissions: { flags: number; revision: number; fillForms: boolean } | null;
  linearized: boolean;
  hasForms: boolean;
  /** A signature field at least, signed or not. */
  hasSignatures: boolean;
  /**
   * How many of its signature fields hold a signature, their own or a parent's, on the document
   * as it stands; the signatures are not verified.
   */
  signedSignatureFields: number;
  /** The part and conformance the XMP claims ("3A"). */
  pdfa: string | null;
  /** The document information's text entries, as written. */
  info: Record<string, string>;
}

/** A part of a page's image, in pixels of the whole page's image at the scale (turned as
 * asked), from its top-left corner: a tile of a page shown larger than the screen. */
export interface Clip {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** A page rendered for a canvas: `new ImageData(pixels, width, height)`. */
export interface RenderedPage {
  width: number;
  height: number;
  /** RGBA, 4 bytes per pixel, row by row from the top, opaque over white. */
  pixels: Uint8ClampedArray;
}

export interface PhotoPages {
  added: number;
  /** The photos, from 0, that could not be read. */
  unreadable: number[];
}

export interface OutlineEntry {
  /** From 1. */
  level: number;
  title: string;
  /** From 1; null when the entry leads nowhere in the document. */
  pageNumber: number | null;
}

/** Where a link leads: a page of this document, a URI, another file, a named action, or
 * nowhere sealwax can tell (`name`: the action's type, null for a broken destination). */
export type LinkTarget =
  | { kind: "page"; pageNumber: number }
  | { kind: "uri"; uri: string }
  | { kind: "file"; file: string; pageNumber: number | null }
  | { kind: "named"; name: string }
  | { kind: "unknown"; name: string | null };

/** A file a document embeds. */
export interface Attachment {
  /** Its file name. */
  name: string;
  /** Its key in `/EmbeddedFiles`; null for a file attachment annotation's. */
  key: string | null;
  description: string | null;
  mimeType: string | null;
  /** As declared. */
  size: number | null;
  /** PDF dates as written ("D:20261118120000Z"). */
  created: string | null;
  modified: string | null;
  /** "Source", "Data", "Alternative"... */
  relationship: string | null;
  /** For a file attachment annotation: its page (from 1) and its rectangle. */
  pageNumber: number | null;
  rect: Box | null;
}

/** A file to embed; what is left out is guessed (the MIME type) or "Unspecified". */
export interface NewAttachment {
  description?: string;
  mimeType?: string;
  /** "Source", "Data", "Alternative", "Supplement", "EncryptedPayload", "FormData", "Schema". */
  relationship?: string;
  /** A PDF date ("D:20261118120000Z"), which PDF/A-3 asks for. */
  modified?: string;
}

/** An image a page draws. */
export interface PageImage {
  /** The box its unit square covers, in the page's default user space. */
  bbox: Box;
  /** The matrix mapping its unit square there. */
  transform: [number, number, number, number, number, number];
  /** Pixels, as stored. */
  width: number;
  height: number;
  /** Its object number; null for an image written in the content (`BI`). */
  xref: number | null;
  /** "DeviceRGB", "ICCBased"...; null when not named (a stencil mask). */
  colorSpace: string | null;
  bitsPerComponent: number | null;
  filters: string[];
  /** A mask that paints the fill colour. */
  stencil: boolean;
  /** It has a soft mask or a mask. */
  masked: boolean;
}

/** An image extracted: as stored (JPEG, JPEG 2000), or a PNG of its pixels. */
export interface ExtractedImage {
  ext: "jpeg" | "jpx" | "png";
  image: Uint8Array;
  width: number;
  height: number;
}

/** A link of a page: its rectangle, in the page's default user space, and where it leads. */
export type Link = { rect: Box } & LinkTarget;

/** How a shape is painted: its inside filled (`f`), its outline stroked (`S`), or both (`B`, or
 * the path filled then stroked where it was filled). */
export interface Painted {
  filled: boolean;
  stroked: boolean;
}

/** A straight segment, from where it starts to where it ends. */
export interface DrawnLine extends Painted {
  from: [number, number];
  to: [number, number];
  /**
   * The subpath it belongs to: the lines of one subpath (from a move to the next move or closing,
   * painted at once) share this number, no other line has it. The numbers grow in the order of
   * the content, with gaps.
   */
  subpath: number;
}

export interface DrawnRectangle extends Painted {
  box: Box;
}

export interface DrawnQuad extends Painted {
  /** Its four corners, in order. */
  corners: [[number, number], [number, number], [number, number], [number, number]];
}

/**
 * What a page paints with straight lines, in its default user space (unrotated, y up), as MuPDF's
 * drawings give it: clipping paths, text and shadings paint nothing here. A shape both filled and
 * stroked counts once.
 */
export interface Drawings {
  /**
   * Each straight segment of a path, and the side that closes a subpath away from its start. A
   * rectangle's sides are not repeated here; a curve whose control points lie on its ends is a
   * line.
   */
  lines: DrawnLine[];
  /**
   * Each rectangle whose sides stay along the axes on the page: a `re`, or a subpath of four
   * corners closed by `h`. Filled with its fourth side drawn back to its start rather than
   * closed by `h`, it is four lines, as in MuPDF; only stroked, a rectangle.
   */
  rectangles: DrawnRectangle[];
  /** Each such rectangle the transformation turns off the axes. A rectangle or a quad is a subpath of its own. */
  quads: DrawnQuad[];
}

/** A word in unrotated PDF user space. Indices start at zero within the page, block and line. */
export interface Word {
  text: string;
  bbox: Box;
  block: number;
  line: number;
  word: number;
}

export interface TextLine {
  bbox: Box;
  direction: [number, number];
  words: Word[];
}

export interface TextBlock {
  bbox: Box;
  lines: TextLine[];
}

/** Top-left, top-right, bottom-left and bottom-right, relative to the writing direction. */
export type TextQuad = [[number, number], [number, number], [number, number], [number, number]];

/** A glyph a page draws, in its default user space (unrotated, y up). */
export interface Glyph {
  /** What it means (`ToUnicode`, its encoding or its name), a ligature's letters included. */
  text: string | null;
  /** Where its origin lands. */
  origin: [number, number];
  /** Where the next glyph's origin would land without spacing (its advance). */
  end: [number, number];
  /** From its origin to its end, from its font's descent to its ascent, as MuPDF gives it. */
  bbox: Box;
  /** The box of its outline; null when it has none (a space). */
  ink: Box | null;
  /** The size it is drawn at, as MuPDF gives it (less than the font size for a squeezed em). */
  size: number;
  /** The direction of its baseline, a unit vector. */
  direction: [number, number];
  /** The font's `/BaseFont` as written (subset prefix included), when known. */
  font: string | null;
  /** Drawn in an invisible render mode: the text layer over a scan, usually. */
  invisible: boolean;
  /** Repeats the glyph shown before it (text drawn twice to look bold): a reader shows it once. */
  overdrawn: boolean;
  /** What an `/ActualText` around it says it reads as: the whole text on the first glyph it covers, "" on the others. */
  actualText: string | null;
  /** Drawn by an annotation's appearance rather than by the page's content. */
  annotation: boolean;
}
"#;
