//! The default appearance of a variable text (`/DA`, ISO 32000-1 12.7.3.3): the operators a
//! viewer runs before drawing the text, as in `/Helv 9 Tf 0 g`.

use sealwax_core::{Dict, Document, Object, Result};

use crate::pdf;
use crate::text::number;

/// What separates the words of a content stream (ISO 32000-1 7.2.2).
const WHITE_SPACE: &[u8] = b"\0\t\n\x0c\r ";

/// What a `/DA` string says: the font size of `Tf`, the colour of the last `g`, `rg` or `k`.
#[derive(Debug, Default)]
pub(crate) struct DefaultAppearance {
    pub(crate) size: Option<f64>,
    pub(crate) color: Option<Vec<f64>>,
    /// The name `Tf` sets.
    pub(crate) font: Option<String>,
}

/// The `/DA` the widget of a field takes: its own, else the nearest of its parents', else the
/// one of the form `acro_form`.
pub(crate) fn of(doc: &Document, acro_form: &Dict, widget: &Dict) -> Result<Option<Vec<u8>>> {
    if let Some(Object::String(da)) = doc.inherited_entry(widget, b"DA")? {
        return Ok(Some(da));
    }
    Ok(match acro_form.get(b"DA") {
        Some(value) => match pdf::resolved(doc, value)? {
            Some(Object::String(da)) => Some(da),
            _ => None,
        },
        None => None,
    })
}

/// The size the default appearance of `widget` sets, 0 when it sets none.
pub(crate) fn size_of(doc: &Document, acro_form: &Dict, widget: &Dict) -> Result<f64> {
    let da = of(doc, acro_form, widget)?.unwrap_or_default();
    Ok(read(&da).size.unwrap_or(0.0))
}

/// Black Helvetica at `size` points (0: the size that fits), under the name the form gives it.
pub(crate) fn helvetica(size: f64) -> Vec<u8> {
    format!("/Helv {} Tf 0 g", number(size)).into_bytes()
}

/// Helvetica at `size` points before what `da` says, for a `da` that sets no font: the colour
/// it sets stays. Black Helvetica alone when `da` says nothing, or has a `Tf` no font can be
/// read from.
pub(crate) fn in_helvetica(da: &[u8], size: f64) -> Vec<u8> {
    if words(da).next().is_none() || words(da).any(|word| word == b"Tf") {
        return helvetica(size);
    }
    let mut out = format!("/Helv {} Tf ", number(size)).into_bytes();
    out.extend_from_slice(da);
    out
}

/// `da` with `size` as the size of each font it sets (`/Name size Tf`), the rest byte for byte.
/// None when the last `Tf` of `da` is not written so, or when it has none: it sets no font.
pub(crate) fn sized(da: &[u8], size: f64) -> Option<Vec<u8>> {
    let words: Vec<(usize, &[u8])> = placed_words(da).collect();
    let last = words.iter().rposition(|(_, word)| *word == b"Tf")?;
    let size = number(size);
    let mut out = Vec::with_capacity(da.len() + size.len());
    let mut copied = 0;
    let mut last_sized = false;
    for (index, window) in words.windows(3).enumerate() {
        let [(_, name), (at, old), (_, operator)] = window else {
            continue;
        };
        if *operator == b"Tf" && name.len() > 1 && name.starts_with(b"/") && operand(old).is_some()
        {
            out.extend_from_slice(&da[copied..*at]);
            out.extend_from_slice(size.as_bytes());
            copied = at + old.len();
            last_sized |= index + 2 == last;
        }
    }
    out.extend_from_slice(&da[copied..]);
    last_sized.then_some(out)
}

/// What `da` says, given as the bytes of a `/DA` or as text. Of several `Tf`, the last one
/// counts, as for a viewer running them.
pub(crate) fn read(da: &(impl AsRef<[u8]> + ?Sized)) -> DefaultAppearance {
    let da = da.as_ref();
    let mut found = DefaultAppearance::default();
    let mut operands: Vec<f64> = Vec::new();
    let mut last_name: Option<String> = None;
    for word in words(da) {
        if let Some(value) = operand(word) {
            operands.push(value);
            continue;
        }
        let wanted = match word {
            b"g" => 1,
            b"rg" => 3,
            b"k" => 4,
            b"Tf" => {
                found.size = operands.last().copied();
                found.font = last_name.take();
                0
            }
            _ => 0,
        };
        if wanted > 0 && operands.len() >= wanted {
            found.color = Some(operands[operands.len() - wanted..].to_vec());
        }
        // A name (the font) does not clear the operands of `Tf`.
        if let Some(name) = word.strip_prefix(b"/") {
            last_name = Some(String::from_utf8_lossy(name).into_owned()).filter(|n| !n.is_empty());
        } else {
            operands.clear();
        }
    }
    found
}

/// The words of `da`, in order.
fn words(da: &[u8]) -> impl Iterator<Item = &[u8]> {
    placed_words(da).map(|(_, word)| word)
}

/// The words of `da`, in order, each with where it starts. White space separates them, and a
/// name starts one wherever its `/` is written: `1 0 0 rg/F1 12 Tf` has seven.
fn placed_words(da: &[u8]) -> impl Iterator<Item = (usize, &[u8])> {
    let white = |at: usize| da.get(at).is_some_and(|byte| WHITE_SPACE.contains(byte));
    let mut at = 0;
    std::iter::from_fn(move || {
        while white(at) {
            at += 1;
        }
        let start = at;
        if start == da.len() {
            return None;
        }
        at += 1;
        while at < da.len() && !white(at) && da[at] != b'/' {
            at += 1;
        }
        Some((start, &da[start..at]))
    })
}

/// The finite number `word` writes.
fn operand(word: &[u8]) -> Option<f64> {
    let value = std::str::from_utf8(word).ok()?.parse::<f64>().ok()?;
    value.is_finite().then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_default_appearance_gives_its_size_and_color() {
        let found = read(b"0 0 1 rg /Helv 11 Tf");
        assert_eq!(found.size, Some(11.0));
        assert_eq!(found.color, Some(vec![0.0, 0.0, 1.0]));
        assert_eq!(found.font.as_deref(), Some("Helv"));
        let found = read(b"/Helv 0 Tf 0.5 g");
        assert_eq!(found.size, Some(0.0));
        assert_eq!(found.color, Some(vec![0.5]));
    }

    #[test]
    fn the_words_of_a_default_appearance_are_split_as_a_content_stream_is() {
        let found = read(b"/F1\t12.5\r\nTf\x000\x0cg");
        assert_eq!(found.size, Some(12.5));
        assert_eq!(found.font.as_deref(), Some("F1"));
        assert_eq!(found.color, Some(vec![0.0]));
    }

    #[test]
    fn a_name_written_against_what_precedes_it_is_a_word_of_its_own() {
        let found = read(b"1 0 0 rg/F1 12 Tf");
        assert_eq!(found.size, Some(12.0));
        assert_eq!(found.font.as_deref(), Some("F1"));
        assert_eq!(found.color, Some(vec![1.0, 0.0, 0.0]));
        assert_eq!(
            sized(b"1 0 0 rg/F1 12 Tf", 9.0).as_deref(),
            Some(&b"1 0 0 rg/F1 9 Tf"[..])
        );
    }

    #[test]
    fn the_last_font_operator_gives_the_size() {
        assert_eq!(read(b"/Helv 12 Tf /F2 8 Tf").size, Some(8.0));
        assert_eq!(read(b"0 g").size, None);
        assert_eq!(read(b"/Helv inf Tf").size, None);
    }

    #[test]
    fn a_size_replaces_the_one_of_each_font_and_nothing_else() {
        let cases: [(&[u8], f64, &[u8]); 3] = [
            (
                b"0.2 0.4 0.6 rg /TiRo 12 Tf",
                9.0,
                b"0.2 0.4 0.6 rg /TiRo 9 Tf",
            ),
            (
                b" /F1\t0  Tf\n1 0 0 rg  2 Tc ",
                10.5,
                b" /F1\t10.5  Tf\n1 0 0 rg  2 Tc ",
            ),
            (
                b"/Helv 12 Tf /F2 8.25 Tf 0 g",
                0.0,
                b"/Helv 0 Tf /F2 0 Tf 0 g",
            ),
        ];
        for (da, size, expected) in cases {
            let sized = sized(da, size).unwrap_or_default();
            assert_eq!(sized, expected, "{}", String::from_utf8_lossy(da));
            assert_eq!(read(&sized).size, Some(size));
        }
    }

    #[test]
    fn a_default_appearance_setting_no_font_takes_no_size() {
        for da in [
            &b""[..],
            b"0 g",
            b"Tf",
            b"12 Tf",
            b"/Helv Tf",
            b"12 /Helv Tf",
            b"/ 12 Tf",
            b"/Helv 12 Tf 0 g 14 Tf",
        ] {
            assert_eq!(sized(da, 9.0), None, "{}", String::from_utf8_lossy(da));
        }
    }

    #[test]
    fn a_default_appearance_without_a_font_keeps_what_it_says_behind_helvetica() {
        assert_eq!(in_helvetica(b"0 0 1 rg", 9.0), b"/Helv 9 Tf 0 0 1 rg");
        assert_eq!(read(&in_helvetica(b"0 0 1 rg", 9.0)).size, Some(9.0));
        for unusable in [&b""[..], b" \n", b"12 Tf 1 0 0 rg", b"/Helv Tf"] {
            assert_eq!(in_helvetica(unusable, 9.0), b"/Helv 9 Tf 0 g");
        }
    }

    #[test]
    fn helvetica_is_written_with_its_size() {
        assert_eq!(helvetica(0.0), b"/Helv 0 Tf 0 g");
        assert_eq!(helvetica(9.0), b"/Helv 9 Tf 0 g");
        assert_eq!(helvetica(10.5), b"/Helv 10.5 Tf 0 g");
    }
}
