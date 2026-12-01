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
    if let Some(Object::String(da)) = pdf::inherited(doc, widget, b"DA")? {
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

/// Black Helvetica at `size` points (0: the size that fits), under the name the form gives it.
pub(crate) fn helvetica(size: f64) -> Vec<u8> {
    format!("/Helv {} Tf 0 g", number(size)).into_bytes()
}

/// What `da` says. Of several `Tf`, the last one counts, as for a viewer running them.
pub(crate) fn read(da: &[u8]) -> DefaultAppearance {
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
    da.split(|byte| WHITE_SPACE.contains(byte))
        .filter(|word| !word.is_empty())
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
    fn the_last_font_operator_gives_the_size() {
        assert_eq!(read(b"/Helv 12 Tf /F2 8 Tf").size, Some(8.0));
        assert_eq!(read(b"0 g").size, None);
        assert_eq!(read(b"/Helv inf Tf").size, None);
    }

    #[test]
    fn helvetica_is_written_with_its_size() {
        assert_eq!(helvetica(0.0), b"/Helv 0 Tf 0 g");
        assert_eq!(helvetica(9.0), b"/Helv 9 Tf 0 g");
        assert_eq!(helvetica(10.5), b"/Helv 10.5 Tf 0 g");
    }
}
