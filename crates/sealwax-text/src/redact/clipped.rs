//! Text that clips (`Tr` 4 to 7): what is painted next shows through its glyphs only. hayro sets no
//! clip at `ET` when no glyph with an outline is left, and all would then show: a text object whose
//! glyphs that clip are all taken out ends with a clip of nothing.

use std::collections::HashMap;
use std::ops::Range;

use hayro_font::{CharCode, Font, FontGlyph};

use super::shown::Shown;
use super::{Plan, Source, State, Walker};
use crate::scan::Op;

/// What ends a text object whose glyphs that clipped are all taken out.
const CLIPS_NOTHING: &[u8] = b"ET 0 0 0 0 re W n";

/// The text objects of each content that show text clipping: by the start of their `ET`, its range
/// and the indexes of the operators showing that text.
pub(super) type TextClips = HashMap<Source, HashMap<usize, (Range<usize>, Vec<usize>)>>;

impl Walker<'_, '_> {
    /// Operator `op`, the `index`th of the content of `source`: a text object starts or ends, or
    /// shows text that clips.
    pub(super) fn note_clipping(
        &mut self,
        source: Source,
        (index, op): (usize, &Op),
        operator: &[u8],
        state: &State<'_>,
    ) {
        match operator {
            b"BT" => {
                self.open_clips.remove(&source);
            }
            b"Tj" | b"TJ" | b"'" | b"\"" if state.clips_text => {
                self.open_clips.entry(source).or_default().push(index);
            }
            b"ET" => {
                if let Some(shows) = self.open_clips.remove(&source) {
                    let end = (op.start..op.end, shows);
                    self.text_clips
                        .entry(source)
                        .or_default()
                        .insert(op.start, end);
                }
            }
            _ => {}
        }
    }
}

/// Whether `code` adds its outline to the clip, as hayro reads it: a Type 3 glyph does not.
pub(super) fn outlined(font: Option<&Font<'_>>, code: CharCode) -> bool {
    font.is_some_and(|font| match font.glyph(font.map_code(code), code) {
        FontGlyph::Outline(glyph) => glyph.outline().segments().next().is_some(),
        FontGlyph::Type3(_) => false,
    })
}

/// End with a clip of nothing the text objects of `source`, of `clips`, whose glyphs that clipped
/// are all taken out, `shown` being the operators showing text.
pub(super) fn clip_nothing(
    plan: &mut Plan,
    source: Source,
    clips: HashMap<usize, (Range<usize>, Vec<usize>)>,
    shown: &HashMap<usize, (Range<usize>, Shown)>,
) {
    for (end, shows) in clips.into_values() {
        let shows: Vec<&Shown> = shows
            .iter()
            .filter_map(|index| shown.get(index).map(|(_, shown)| shown))
            .collect();
        let clipped = shows.iter().any(|shown| !shown.clipping.is_empty());
        let all_gone = shows
            .iter()
            .all(|shown| shown.clipping.is_subset(&shown.removed));
        if clipped && all_gone {
            let cuts = plan.cuts.entry(source).or_default();
            cuts.push((end, CLIPS_NOTHING.to_vec()));
        }
    }
}
