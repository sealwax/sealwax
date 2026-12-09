//! Text of almost no size moves what follows by the space between its characters, which the
//! adjustments of a `TJ`, multiplied by the size, cannot say: around them the font is set at a
//! size of 1, then back.

use hayro_interpret::hayro_syntax::object::{MaybeRef, ObjectIdentifier};
use hayro_interpret::hayro_syntax::page::Resources;

use super::State;
use super::shown::{FLAT, Showing, number_text};
use crate::scan::object_end;

/// The operators that set the font at a size of 1, then as it was.
#[derive(Debug, Clone)]
pub(super) struct Resized {
    pub(super) to_one: Vec<u8>,
    pub(super) back: Vec<u8>,
}

/// What sets the font of `showing` at a size of 1 and back, when its size asks for it: the name
/// of the `Tf` of this content that set it, else one `resources` give the font.
pub(super) fn resized(
    showing: &Showing<'_>,
    state: &State<'_>,
    resources: &Resources<'_>,
) -> Option<Resized> {
    if state.size.abs() >= FLAT {
        return None;
    }
    if let Some(set) = state.font_set.clone() {
        let name = set.start..object_end(showing.content, set.start);
        let mut to_one = showing.content[name].to_vec();
        to_one.extend_from_slice(b" 1 Tf ");
        let back = showing.content[set].to_vec();
        return Some(Resized { to_one, back });
    }
    // Set by a graphics state, or by the content that draws this one.
    let name = name_of(resources, state.font_id?)?;
    let size = number_text(state.size);
    Some(Resized {
        to_one: [&name[..], b" 1 Tf "].concat(),
        back: [&name[..], b" ", size.as_bytes(), b" Tf"].concat(),
    })
}

/// The name `resources` give the font numbered `id`, as a content writes it.
fn name_of(resources: &Resources<'_>, id: ObjectIdentifier) -> Option<Vec<u8>> {
    resources
        .fonts
        .entries()
        .find_map(|(name, font)| match font {
            MaybeRef::Ref(font) if ObjectIdentifier::from(font) == id => Some(written_name(&name)),
            _ => None,
        })
}

/// `name` as a content writes it: a slash, then its bytes, as `#xx` those that cannot stand.
fn written_name(name: &[u8]) -> Vec<u8> {
    let mut out = vec![b'/'];
    for byte in name {
        if byte.is_ascii_graphic() && !b"#/%()<>[]{}".contains(byte) {
            out.push(*byte);
        } else {
            out.extend_from_slice(format!("#{byte:02X}").as_bytes());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::written_name;

    #[test]
    fn a_name_is_written_as_it_reads_back() {
        assert_eq!(written_name(b"F1"), b"/F1");
        assert_eq!(written_name(b"a b#(c)"), b"/a#20b#23#28c#29");
    }
}
