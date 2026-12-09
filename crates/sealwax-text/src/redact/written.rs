//! A content written again: its operators without what was taken out of them, what it draws
//! written anew, and the resources that name this.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use sealwax_core::{Dict, Document, Name, ObjId, Object};

use super::forms::masked_by;
use super::{Blanked, Plan, Replacement, Source, compressed_stream, dict_of, resources_source};
use crate::scan::{Operand, operands, operator, operators};

/// The content of `source` with its text-showing operators written again, what draws the forms
/// copied (`Do`, or `gs` for a soft mask) drawing the copies, and its resources naming them.
pub(super) fn rewrite_content(
    doc: &mut Document,
    plan: &Plan,
    source: Source,
    content: &[u8],
    resources: Option<Object>,
    drawn: &Drawn,
    used_names: &mut HashSet<Vec<u8>>,
) -> sealwax_core::Result<(Vec<u8>, Option<Object>)> {
    let mut dict = dict_of(doc, resources.as_ref())?;
    let borrowed = plan.borrowed.get(&resources_source(plan, source));
    let patterns = dict_of(doc, dict.get(b"Pattern"))?;
    let mut patterns_gone = patterns_gone(plan, source, &patterns);
    // A Type 3 glyph paints with it elsewhere: what it paints is no secret.
    patterns_gone.retain(|name| borrowed.is_none_or(|names| !names.patterns.contains(name)));
    let mut replacements = operators_again(plan, source, &patterns_gone);
    let mut instead = Again::default();
    let images = images_again(doc, plan, source, used_names, &mut replacements)?;
    let mut objects = written_for(content, images, &mut instead.objects);
    let states = dict_of(doc, dict.get(Kind::State.key()))?;
    let forms = forms_again(doc, plan, source, drawn, &states, &mut replacements)?;
    objects.extend(written_for(content, forms.objects, &mut instead.objects));
    let masked = written_for(content, forms.states, &mut instead.states);
    let data = replaced(content, replacements);
    let after = Names::of(&data);
    let xobjects = dict_of(doc, dict.get(Kind::Object.key()))?;
    let objects_gone = drawn.gone(plan, source, &after, Kind::Object, &xobjects);
    let states_gone = drawn.gone(plan, source, &after, Kind::State, &states);
    let lent = |kind| {
        borrowed
            .into_iter()
            .flat_map(move |names| names.of_kind(kind))
    };
    objects.extend(lent_again(
        lent(Kind::Object),
        &objects_gone,
        &instead.objects,
    ));
    let mut masked = masked;
    masked.extend(lent_again(lent(Kind::State), &states_gone, &instead.states));
    let mut changed = false;
    for (key, named, gone, added) in [
        (Kind::Object.key(), xobjects, objects_gone, objects),
        (Kind::State.key(), states, states_gone, masked),
        (
            b"Pattern",
            patterns,
            patterns_gone.into_iter().collect(),
            Vec::new(),
        ),
    ] {
        if gone.is_empty() && added.is_empty() {
            continue;
        }
        changed = true;
        used_names.extend(named.iter().map(|(name, _)| name.as_bytes().to_vec()));
        dict.insert(Name::new(key.to_vec()), renamed(named, &gone, added));
    }
    Ok((
        data,
        if changed {
            Some(Object::Dict(dict))
        } else {
            resources
        },
    ))
}

/// What `again` writes under new names, each with the range of `content` it draws: the names, and
/// in `instead` what the name drawn there before now stands for, the first time.
fn written_for(
    content: &[u8],
    again: Vec<WrittenFor>,
    instead: &mut Vec<(Vec<u8>, Object)>,
) -> Vec<(Vec<u8>, Object)> {
    let mut named = Vec::new();
    for (range, name, object) in again {
        let before = Names::of(content.get(range).unwrap_or_default());
        let before = before.objects.iter().chain(&before.states).next();
        if let Some(before) = before.filter(|before| !instead.iter().any(|(n, _)| n == *before)) {
            instead.push((before.clone(), object.clone()));
        }
        named.push((name, object));
    }
    named
}

/// The names that leave the resources, `gone`, that Type 3 glyphs drawing with them still name
/// (`lent`): each stands for what was written in place of what it named, or goes with it when that
/// was taken out whole. What it named would still be reached.
fn lent_again<'n>(
    lent: impl Iterator<Item = &'n Vec<u8>>,
    gone: &[Vec<u8>],
    instead: &[(Vec<u8>, Object)],
) -> Vec<(Vec<u8>, Object)> {
    let lent: HashSet<&Vec<u8>> = lent.collect();
    instead
        .iter()
        .filter(|(name, _)| lent.contains(name) && gone.contains(name))
        .cloned()
        .collect()
}

/// `named` without the names `gone`, and with those `added`.
fn renamed(mut named: Dict, gone: &[Vec<u8>], added: Vec<(Vec<u8>, Object)>) -> Object {
    for name in gone {
        named.remove(name);
    }
    for (name, object) in added {
        named.insert(Name::new(name), object);
    }
    Object::Dict(named)
}

/// The operators of `source` written otherwise: those showing text, those taken out, and those
/// making a pattern that is gone the colour, which make it black: nothing left paints with it.
fn operators_again(
    plan: &Plan,
    source: Source,
    patterns_gone: &HashSet<Vec<u8>>,
) -> Vec<Replacement> {
    let shown = plan.shown.get(&source).into_iter().flatten();
    let cuts = plan.cuts.get(&source).into_iter().flatten();
    let sets = plan.pattern_sets.get(&source).into_iter().flatten();
    let blackened = sets
        .filter(|(_, name, _)| patterns_gone.contains(name))
        .map(|(range, _, stroke)| {
            let black: &[u8] = if *stroke { b"0 G" } else { b"0 g" };
            (range.clone(), black.to_vec())
        });
    shown
        .map(|(range, shown)| (range.clone(), shown.rewritten()))
        .chain(cuts.cloned())
        .chain(blackened)
        .collect()
}

/// The images `source` draws under an area, written anew, each with what drew it and its name.
fn images_again(
    doc: &mut Document,
    plan: &Plan,
    source: Source,
    used_names: &mut HashSet<Vec<u8>>,
    replacements: &mut Vec<Replacement>,
) -> sealwax_core::Result<Vec<WrittenFor>> {
    let mut added = Vec::new();
    for (range, image) in plan.images.get(&source).into_iter().flatten() {
        let id = image_object(doc, image)?;
        let name = fresh_image_name(used_names);
        replacements.push((range.clone(), call(&name, Kind::Object)));
        added.push((range.clone(), name, Object::Ref(id)));
    }
    Ok(added)
}

/// What is written anew, with the range of the operator that drew what it stands for, and its name.
type WrittenFor = (Range<usize>, Vec<u8>, Object);

/// Objects and graphics states by their names.
struct Again<T = (Vec<u8>, Object)> {
    objects: Vec<T>,
    states: Vec<T>,
}

impl<T> Default for Again<T> {
    fn default() -> Self {
        Self {
            objects: Vec::new(),
            states: Vec::new(),
        }
    }
}

/// The forms copied for a content, and the graphics states they mask, each with an operator that
/// drew it.
fn forms_again(
    doc: &Document,
    plan: &Plan,
    source: Source,
    drawn: &Drawn,
    states: &Dict,
    replacements: &mut Vec<Replacement>,
) -> sealwax_core::Result<Again<WrittenFor>> {
    let mut again = Again::default();
    for draw in drawn.children.get(&source).into_iter().flatten() {
        let Some((name, copy)) = drawn.copies.get(draw) else {
            continue;
        };
        let entry = &plan.draws[*draw];
        let drew = entry.ops.first().cloned().unwrap_or_default();
        let kind = if let Some(state) = &entry.state {
            let masked = masked_by(doc, states, state, *copy)?;
            again.states.push((drew, name.clone(), masked));
            Kind::State
        } else {
            again.objects.push((drew, name.clone(), Object::Ref(*copy)));
            Kind::Object
        };
        let call = call(name, kind);
        replacements.extend(entry.ops.iter().map(|op| (op.clone(), call.clone())));
    }
    Ok(again)
}

/// The operator that draws what `name` names.
fn call(name: &[u8], kind: Kind) -> Vec<u8> {
    let operator: &[u8] = match kind {
        Kind::Object => b" Do",
        Kind::State => b" gs",
    };
    [b"/", name, operator].concat()
}

/// `content` with the ranges of `replacements` written over, in the order of their starts; a
/// range overlapping the one before is left out.
pub(super) fn replaced(content: &[u8], mut replacements: Vec<(Range<usize>, Vec<u8>)>) -> Vec<u8> {
    replacements.sort_by_key(|(range, _)| range.start);
    let mut out = Vec::with_capacity(content.len());
    let mut copied = 0;
    for (range, bytes) in replacements {
        if range.start < copied || range.end > content.len() {
            continue;
        }
        out.extend_from_slice(&content[copied..range.start]);
        out.push(b' ');
        out.extend_from_slice(&bytes);
        out.push(b' ');
        copied = range.end;
    }
    out.extend_from_slice(&content[copied..]);
    out
}

/// A name for an image written anew, no other name of the page's.
fn fresh_image_name(used: &mut HashSet<Vec<u8>>) -> Vec<u8> {
    (0..)
        .map(|n| format!("SwImage{n}").into_bytes())
        .find(|name| used.insert(name.clone()))
        .unwrap_or_default()
}

/// The image written anew: RGB or gray, 8 bits per component, its soft mask beside it; a stencil
/// mask of 1 bit per pixel, 0 painting.
fn image_object(doc: &mut Document, image: &Blanked) -> sealwax_core::Result<ObjId> {
    let mut dict = Dict::new();
    dict.insert("Type", Name::from("XObject"));
    dict.insert("Subtype", Name::from("Image"));
    dict.insert("Width", i64::from(image.width));
    dict.insert("Height", i64::from(image.height));
    if image.interpolate {
        dict.insert("Interpolate", Object::Bool(true));
    }
    if image.channels == 0 {
        dict.insert("ImageMask", Object::Bool(true));
        dict.insert("BitsPerComponent", 1_i64);
    } else {
        dict.insert(
            "ColorSpace",
            Name::from(if image.channels == 3 {
                "DeviceRGB"
            } else {
                "DeviceGray"
            }),
        );
        dict.insert("BitsPerComponent", 8_i64);
    }
    if let Some((width, height, alpha)) = &image.alpha {
        let mut mask = Dict::new();
        mask.insert("Type", Name::from("XObject"));
        mask.insert("Subtype", Name::from("Image"));
        mask.insert("Width", i64::from(*width));
        mask.insert("Height", i64::from(*height));
        mask.insert("ColorSpace", Name::from("DeviceGray"));
        mask.insert("BitsPerComponent", 8_i64);
        let mask = doc.add_object(compressed_stream(mask, alpha.clone()))?;
        dict.insert("SMask", Object::Ref(mask));
    }
    doc.add_object(compressed_stream(dict, image.data.clone()))
}

/// A name for the copy drawing `draw`, no other name of the page's.
pub(super) fn fresh_name(used: &mut HashSet<Vec<u8>>, draw: usize) -> Vec<u8> {
    let mut suffix = 0;
    loop {
        let name = if suffix == 0 {
            format!("SwRedacted{draw}")
        } else {
            format!("SwRedacted{draw}_{suffix}")
        }
        .into_bytes();
        if used.insert(name.clone()) {
            return name;
        }
        suffix += 1;
    }
}

/// The names of `patterns`, those `source` reads, that leave the resources: those only what was
/// taken out painted with, and the other names of the same patterns, which nothing paints with.
fn patterns_gone(plan: &Plan, source: Source, patterns: &Dict) -> HashSet<Vec<u8>> {
    let scope = resources_source(plan, source);
    let empty = HashSet::new();
    let taken = plan.patterns_taken.get(&scope).unwrap_or(&empty);
    let kept = plan.patterns_kept.get(&scope).unwrap_or(&empty);
    let gone: HashSet<Vec<u8>> = taken.difference(kept).cloned().collect();
    let aliases = aliases(patterns, &gone, |name| kept.contains(name));
    gone.into_iter().chain(aliases).collect()
}

/// The names in `named` that lead where one of the names `gone` does, `used` ones apart: the
/// content taken out would still be reached through them.
fn aliases(named: &Dict, gone: &HashSet<Vec<u8>>, used: impl Fn(&[u8]) -> bool) -> Vec<Vec<u8>> {
    let objects: HashSet<ObjId> = gone
        .iter()
        .filter_map(|name| named.get(name).and_then(Object::as_ref_id))
        .collect();
    named
        .iter()
        .filter(|(_, object)| object.as_ref_id().is_some_and(|id| objects.contains(&id)))
        .map(|(name, _)| name.as_bytes())
        .filter(|name| !gone.contains(*name) && !used(name))
        .map(<[u8]>::to_vec)
        .collect()
}

/// Who draws what before anything is written anew, read once for all the copies.
pub(super) struct Drawn {
    /// The names each form draws.
    by_form: HashMap<ObjId, Names>,
    /// The names drawn from the resources of each source, by all that reads them.
    from: HashMap<Source, Names>,
    /// The drawings each source makes.
    children: HashMap<Source, Vec<usize>>,
    /// The copies made so far, by drawing, and the name each is drawn by: a copy has resources
    /// of its own.
    pub(super) copies: HashMap<usize, (Vec<u8>, ObjId)>,
}

impl Drawn {
    pub(super) fn new(plan: &Plan, content: &[u8]) -> Self {
        let by_form: HashMap<_, _> = plan
            .forms
            .iter()
            .map(|(id, form)| (*id, Names::of(form)))
            .collect();
        let mut from = HashMap::from([(Source::Page, Names::of(content))]);
        let mut children: HashMap<Source, Vec<usize>> = HashMap::new();
        for (draw, entry) in plan.draws.iter().enumerate() {
            children.entry(entry.parent).or_default().push(draw);
            let scope = resources_source(plan, Source::Draw(draw));
            if let Some(names) = by_form.get(&entry.form) {
                from.entry(scope).or_default().extend(names);
            }
        }
        Self {
            by_form,
            from,
            children,
            copies: HashMap::new(),
        }
    }

    /// The names of `named`, the objects or the states `source` reads, that leave its resources,
    /// its content now naming those of `after`: those named before (an image blanked or taken out,
    /// a form copied) that nothing reading them names any longer, and the other names of the same
    /// objects. The page would still reach what was taken out. Any other name nothing here drew
    /// stays: a Type 3 glyph may draw it.
    fn gone(
        &self,
        plan: &Plan,
        source: Source,
        after: &Names,
        kind: Kind,
        named: &Dict,
    ) -> Vec<Vec<u8>> {
        let mut needed = after.of_kind(kind).clone();
        let mut reading: Vec<usize> = self.children.get(&source).cloned().unwrap_or_default();
        while let Some(draw) = reading.pop() {
            let entry = &plan.draws[draw];
            if entry.own_resources || self.copies.contains_key(&draw) {
                continue;
            }
            let names = self
                .by_form
                .get(&entry.form)
                .map(|names| names.of_kind(kind));
            needed.extend(names.into_iter().flatten().cloned());
            reading.extend(self.children.get(&Source::Draw(draw)).into_iter().flatten());
        }
        let gone: HashSet<Vec<u8>> = self
            .from
            .get(&resources_source(plan, source))
            .into_iter()
            .flat_map(|names| names.of_kind(kind))
            .filter(|name| !needed.contains(*name) && named.get(name).is_some())
            .cloned()
            .collect();
        let aliases = aliases(named, &gone, |name| needed.contains(name));
        gone.into_iter().chain(aliases).collect()
    }
}

/// What draws a form: its name is among the objects, or is that of a graphics state it masks.
#[derive(Debug, Clone, Copy)]
pub(super) enum Kind {
    Object,
    State,
}

impl Kind {
    /// Its entry in the resources.
    pub(super) fn key(self) -> &'static [u8] {
        match self {
            Self::Object => b"XObject",
            Self::State => b"ExtGState",
        }
    }
}

/// The names a content draws (`Do`), those of the graphics states it sets (`gs`) and those of the
/// patterns it paints with (`scn`, `SCN`).
#[derive(Default)]
pub(super) struct Names {
    objects: HashSet<Vec<u8>>,
    states: HashSet<Vec<u8>>,
    patterns: HashSet<Vec<u8>>,
}

impl Names {
    pub(super) fn of(content: &[u8]) -> Self {
        let mut names = Self::default();
        for op in &operators(content) {
            let named = match &*operator(content, op) {
                b"Do" => &mut names.objects,
                b"gs" => &mut names.states,
                b"scn" | b"SCN" => &mut names.patterns,
                _ => continue,
            };
            if let Some(Operand::Name(name)) = operands(content, op).pop() {
                named.insert(name);
            }
        }
        names
    }

    pub(super) fn objects(&self) -> &HashSet<Vec<u8>> {
        &self.objects
    }

    fn of_kind(&self, kind: Kind) -> &HashSet<Vec<u8>> {
        match kind {
            Kind::Object => &self.objects,
            Kind::State => &self.states,
        }
    }

    pub(super) fn extend(&mut self, others: &Self) {
        self.objects.extend(others.objects.iter().cloned());
        self.states.extend(others.states.iter().cloned());
        self.patterns.extend(others.patterns.iter().cloned());
    }
}
