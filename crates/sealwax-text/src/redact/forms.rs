//! The form XObjects drawn, by a `Do` or as the group of the soft mask a graphics state sets: what
//! that shows, all that is painted through it shows.

use std::iter;
use std::ops::Range;

use hayro_interpret::hayro_syntax::object::{Array, Dict as HayroDict, Stream as HayroStream};
use hayro_interpret::hayro_syntax::page::Resources;
use hayro_interpret::kurbo::Affine;
use sealwax_core::{Dict, Document, Name, ObjId, Object};

use super::{MAX_DEPTH, Source, State, Walker, decoded_content, dict_of, object_id};
use crate::scan::Op;

/// A form XObject drawn.
#[derive(Debug, Clone)]
pub(super) struct Draw {
    pub(super) form: ObjId,
    /// The content whose operators draw it.
    pub(super) parent: Source,
    /// Those operators, in the parent's content: a `Do`, or each `gs` that sets the same mask.
    pub(super) ops: Vec<Range<usize>>,
    /// The graphics state whose soft mask it is, when it is one.
    pub(super) state: Option<Vec<u8>>,
    /// The form has resources of its own (else it uses its parent's).
    pub(super) own_resources: bool,
}

/// A mask set: by which content, the graphics state, and the matrix set then.
pub(super) type MaskKey = (Source, Vec<u8>, [u64; 6]);

/// A mask read: how it is drawn, and whether it lost content.
#[derive(Debug, Clone, Copy)]
pub(super) struct Mask {
    draw: usize,
    lost: bool,
}

impl<'a> Walker<'a, '_> {
    /// Read `form`, drawn by operator `op` of `source` (as the mask of graphics state `mask`, or by
    /// a `Do`), from `state`: how it is drawn.
    pub(super) fn draw(
        &mut self,
        (source, op, mask): (Source, &Op, Option<&[u8]>),
        form: &HayroStream<'a>,
        around: &Resources<'a>,
        mut state: State<'a>,
        depth: usize,
    ) -> sealwax_core::Result<usize> {
        self.limits.check_time()?;
        if depth >= MAX_DEPTH {
            return Err(sealwax_core::Error::LimitExceeded {
                what: "redaction form depth",
            });
        }
        let dict = form.dict();
        let id = object_id(form.obj_id());
        let data = decoded_content(form)?;
        self.plan.forms.entry(id).or_insert_with(|| data.to_vec());
        let matrix = dict
            .get::<Array<'a>>(b"Matrix")
            .map(|array| array.iter::<f64>().collect::<Vec<f64>>())
            .and_then(|m| <[f64; 6]>::try_from(m).ok())
            .map_or(Affine::IDENTITY, Affine::new);
        state.ctm *= matrix;
        // Set by another content, whose resources may be others.
        state.font_set = None;
        let own = dict.get::<HayroDict<'a>>(b"Resources").map(Resources::new);
        let draw = self.plan.draws.len();
        let drawing = op.start..op.end;
        self.plan.draws.push(Draw {
            form: id,
            parent: source,
            ops: iter::once(drawing).collect(),
            state: mask.map(<[u8]>::to_vec),
            own_resources: own.is_some(),
        });
        let resources = own.as_ref().unwrap_or(around);
        self.walk(Source::Draw(draw), &data, resources, state, depth + 1)?;
        Ok(draw)
    }

    /// Read the group of the soft mask graphics state `name` sets, if it sets one: once for all the
    /// times `source` sets it at the same place.
    pub(super) fn set_mask(
        &mut self,
        source: Source,
        op: &Op,
        name: &[u8],
        resources: &Resources<'a>,
        state: &State<'a>,
        depth: usize,
    ) -> sealwax_core::Result<()> {
        let group = resources
            .ext_g_states
            .get::<HayroDict<'a>>(name)
            .and_then(|graphics| graphics.get::<HayroDict<'a>>(b"SMask"))
            .and_then(|mask| mask.get::<HayroStream<'a>>(b"G"));
        let Some(group) = group else {
            return Ok(());
        };
        let place = state.ctm.as_coeffs().map(f64::to_bits);
        let key = (source, name.to_vec(), place);
        if let Some(Mask { draw, lost }) = self.masks.get(&key).copied() {
            self.plan.draws[draw].ops.push(op.start..op.end);
            if lost {
                self.lose();
            }
            return Ok(());
        }
        let before = self.taken;
        let initial = State {
            ctm: state.ctm,
            in_mask: true,
            ..State::default()
        };
        let draw = self.draw((source, op, Some(name)), &group, resources, initial, depth)?;
        let lost = self.taken != before;
        self.masks.insert(key, Mask { draw, lost });
        Ok(())
    }
}

/// Graphics state `name` of `states`, its soft mask being of group `group`.
pub(super) fn masked_by(
    doc: &Document,
    states: &Dict,
    name: &[u8],
    group: ObjId,
) -> sealwax_core::Result<Object> {
    let mut state = dict_of(doc, states.get(name))?;
    let mut mask = dict_of(doc, state.get(b"SMask"))?;
    mask.insert("G", Object::Ref(group));
    state.insert(Name::from("SMask"), Object::Dict(mask));
    Ok(Object::Dict(state))
}
