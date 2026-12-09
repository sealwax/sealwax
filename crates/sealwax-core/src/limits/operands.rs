//! The operands hayro takes for each operator.

use hayro_syntax::content::Instruction;
use hayro_syntax::object::{Name, Object};

/// The last operand of `instruction`, when it is a name: the resource most operators use.
pub(super) fn last_name<'a>(instruction: &Instruction<'_, 'a>) -> Option<Name<'a>> {
    match instruction.operands().last()? {
        Object::Name(name) => Some(name.clone()),
        _ => None,
    }
}

/// The last name among the operands of `instruction`: the pattern of `scn`, wherever it is.
pub(super) fn any_name<'a>(instruction: &Instruction<'_, 'a>) -> Option<Name<'a>> {
    let names = instruction.operands().filter_map(|operand| match operand {
        Object::Name(name) => Some(name.clone()),
        _ => None,
    });
    names.last()
}

/// The first operand of an operator that takes two: hayro takes those next to the operator.
pub(super) fn first_of_two<'b, 'a>(instruction: &Instruction<'b, 'a>) -> Option<&'b Object<'a>> {
    let before = instruction.operands().count().checked_sub(2)?;
    instruction.operands().nth(before)
}

/// The font `instruction`, a `Tf`, sets: none without a name and a size, hayro then keeps the one
/// it has.
pub(super) fn font_name<'a>(instruction: &Instruction<'_, 'a>) -> Option<Name<'a>> {
    match (first_of_two(instruction)?, instruction.operands().last()?) {
        (Object::Name(name), Object::Number(_)) => Some(name.clone()),
        _ => None,
    }
}

/// The bytes the strings of a text-showing operator hold.
pub(super) fn shown_bytes(instruction: &Instruction<'_, '_>) -> u64 {
    let mut shown: u64 = 0;
    shown_strings(instruction, |text| {
        shown = shown.saturating_add(u64::try_from(text.len()).unwrap_or(u64::MAX));
    });
    shown
}

/// Give each string a text-showing operator has to `each`.
pub(super) fn shown_strings(instruction: &Instruction<'_, '_>, mut each: impl FnMut(&[u8])) {
    for operand in instruction.operands() {
        match operand {
            Object::String(text) => each(text.as_bytes()),
            Object::Array(items) => {
                for item in items.iter::<Object<'_>>() {
                    if let Object::String(text) = item {
                        each(text.as_bytes());
                    }
                }
            }
            _ => {}
        }
    }
}
