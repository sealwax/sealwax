//! What hayro spends to find where the images written in a content end.
//!
//! `EI` ends such an image, and may come in its data too. At each one, hayro looks whether content
//! follows, which reads the images that follow, and looks again after each of theirs: the time
//! doubles with each image, and so many calls nest that the stack overflows, which aborts the
//! process. 600 bytes take seconds, and no deadline stops it (hayro issue 1610).
//!
//! The same search is done here, each place looked at once and the time hayro takes added up, so
//! that such content is refused before hayro reads it.

use std::collections::HashMap;

use hayro_syntax::content::{Instruction, Operator, UntypedIter};
use hayro_syntax::object::{Name, Object};
use hayro_syntax::reader::{Reader, ReaderExt};
use memchr::memmem;

use super::work::read_in_vain;
use super::{Limits, exceeded};
use crate::error::Result;

/// The most the search may cost for one content, about a byte read for each: a third of a second.
const MAX_COST: u64 = 1 << 26;
/// What is spent between two looks at the clock.
const CLOCK_EVERY: u64 = 1 << 20;
/// How deep the search may nest.
const MAX_DEPTH: u32 = 64;
/// What going from one `EI` or `BI` to the next costs.
const STEP: u64 = 16;
/// How many bytes looking for `EI` or `BI` passes at the cost of one.
const FOUND_AT_ONCE: usize = 16;
/// How many operators in a row make what follows an `EI` content.
const OPERATORS: usize = 20;
/// The most operands hayro keeps: with as many before its `BI`, an image ends the content.
const MAX_OPERANDS: usize = 33;

/// Check that hayro finds the end of the images written in `data` within bounds, and tell what it
/// spends each time.
pub(super) fn check(data: &[u8], limits: &Limits) -> Result<u64> {
    if ![&b"BI"[..], b"#42", b"#49"]
        .iter()
        .any(|written| memmem::find(data, written).is_some())
    {
        return Ok(0);
    }
    images_of(data, limits).map(|(_, spent)| spent.cost)
}

/// Where the images written in `data` end, and what finding it takes.
fn images_of(data: &[u8], limits: &Limits) -> Result<(Vec<usize>, Spent)> {
    let mut search = Search::new(data, limits);
    let mut spent = Spent::default();
    let mut ends = Vec::new();
    while let Some((at, kept)) = search.next_image(ends.last().copied().unwrap_or(0)) {
        let image = search.image(at, 0)?;
        spent.add(image.spent)?;
        match image.found.filter(|_| kept) {
            Some(end) => ends.push(end),
            None => break,
        }
    }
    Ok((ends, spent))
}

/// What a part of the search takes hayro, which does it again each time.
#[derive(Debug, Clone, Copy, Default)]
struct Spent {
    cost: u64,
    /// The calls nested in it.
    depth: u32,
}

impl Spent {
    fn read(&mut self, cost: u64) -> Result<()> {
        self.add(Self { cost, depth: 0 })
    }

    fn add(&mut self, other: Self) -> Result<()> {
        self.cost = self.cost.saturating_add(other.cost);
        self.depth = self.depth.max(other.depth);
        if self.cost > MAX_COST {
            return Err(exceeded("inline images"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy)]
struct Outcome<T> {
    found: T,
    spent: Spent,
}

struct Search<'d> {
    data: &'d [u8],
    /// `data` with nothing hayro reads as an image in it: its operators, at the same places.
    plain: Vec<u8>,
    /// Where each image ends, by the end of its `BI`: `None` when it has no end.
    images: HashMap<usize, Outcome<Option<usize>>>,
    /// Whether each `EI` ends an image.
    ends: HashMap<usize, Outcome<bool>>,
    /// Whether content is read from each place.
    contents: HashMap<usize, Outcome<bool>>,
    /// What was spent here.
    spent: Spent,
    limits: &'d Limits,
    /// What was spent when the clock is looked at next.
    next_look: u64,
}

impl<'d> Search<'d> {
    fn new(data: &'d [u8], limits: &'d Limits) -> Self {
        let mut plain = data.to_vec();
        for at in memmem::find_iter(data, b"BI") {
            plain[at + 1] = 1;
        }
        // An operator may be written with escapes.
        for at in memchr::memchr_iter(b'#', data) {
            plain[at] = 1;
        }
        Self {
            data,
            plain,
            images: HashMap::new(),
            ends: HashMap::new(),
            contents: HashMap::new(),
            spent: Spent::default(),
            limits,
            next_look: 0,
        }
    }

    /// The end of the first `BI` operator from `at`, and whether hayro has room for its image.
    fn next_image(&self, at: usize) -> Option<(usize, bool)> {
        let mut instructions = UntypedIter::new(&self.plain[at..]);
        while let Some(instruction) = instructions.next() {
            let (operator, end) = self.operator(&instruction)?;
            if *operator == *b"BI" {
                return Some((end, has_room(&instruction)));
            }
        }
        None
    }

    /// The operator of `instruction`, read in `plain`, as `data` writes it, and where it ends.
    fn operator(&self, instruction: &Instruction<'_, '_>) -> Option<(Name<'d>, usize)> {
        let end = super::end_in(&self.plain, instruction.operator)?;
        let written = self.data.get(end - instruction.operator.len()..end)?;
        Some((Name::new_escaped(written)?, end))
    }

    /// Where the image whose `BI` ends at `at` ends, past its `EI` and the blanks after it.
    fn image(&mut self, at: usize, depth: u32) -> Result<Outcome<Option<usize>>> {
        if let Some(known) = self.images.get(&at) {
            return Ok(*known);
        }
        let mut spent = Spent::default();
        let mut found = None;
        let (dictionary, read) = self.dictionary_end(at);
        self.spend(&mut spent, read)?;
        if let Some(start) = dictionary {
            let mut reader = Reader::new(&self.data[start..]);
            if reader.read_white_space().is_some() {
                found = self.end_from(start + reader.offset(), depth, &mut spent)?;
            }
        }
        let outcome = Outcome { found, spent };
        self.images.insert(at, outcome);
        Ok(outcome)
    }

    /// As [`Search::image`], from the start of its data.
    fn end_from(&mut self, mut at: usize, depth: u32, spent: &mut Spent) -> Result<Option<usize>> {
        while let Some(end) = self.find(b"EI", at) {
            self.spend(spent, (end - at) / FOUND_AT_ONCE)?;
            if self.data.get(end + 2).is_some_and(|b| !is_blank(*b)) {
                at = end + 3;
                continue;
            }
            let ends = self.is_end(end, depth)?;
            spent.add(ends.spent)?;
            if ends.found {
                let mut reader = Reader::new(&self.data[end + 2..]);
                reader.skip_white_spaces();
                return Ok(Some(end + 2 + reader.offset()));
            }
            at = end + 2;
        }
        Ok(None)
    }

    /// Whether the `EI` at `at` ends an image: no other `EI` follows before the next image, or
    /// content does.
    fn is_end(&mut self, at: usize, depth: u32) -> Result<Outcome<bool>> {
        if let Some(known) = self.ends.get(&at) {
            return Ok(*known);
        }
        let mut spent = Spent::default();
        let found = self.look_ahead(at + 2, depth, &mut spent)?;
        let outcome = Outcome { found, spent };
        self.ends.insert(at, outcome);
        Ok(outcome)
    }

    fn look_ahead(&mut self, tail: usize, depth: u32, spent: &mut Spent) -> Result<bool> {
        let mut binary = Binary::new(tail);
        let mut content = None;
        let mut at = tail;
        let mut image = self.find(b"BI", tail);
        while at < self.data.len() {
            if image.is_some_and(|image| image < at) {
                image = self.find(b"BI", at);
            }
            let end = self.find(b"EI", at);
            let farthest = end.max(image).unwrap_or(self.data.len());
            self.spend(spent, (farthest - at) / FOUND_AT_ONCE)?;
            spent.read(STEP)?;
            self.spent.read(STEP)?;
            match (end, image) {
                (None, None) => break,
                (Some(end), image) if image.is_none_or(|image| end < image) => {
                    self.spend(spent, end.saturating_sub(binary.at))?;
                    if binary.found_before(self.data, end) {
                        return Ok(false);
                    }
                    let follows = match content {
                        Some(follows) => follows,
                        None => {
                            let read = self.is_content(tail, depth)?;
                            spent.add(read.spent)?;
                            *content.insert(read.found)
                        }
                    };
                    if !follows {
                        return Ok(false);
                    }
                    at = end + 1;
                }
                (_, Some(image)) => {
                    let (dictionary, read) = self.dictionary_end(image + 2);
                    self.spend(spent, read)?;
                    if dictionary.is_some() {
                        break;
                    }
                    at = image + 1;
                }
                (Some(_), None) => break,
            }
        }
        Ok(true)
    }

    /// Whether what starts at `at` reads as content: it shows text, or has [`OPERATORS`] operators
    /// and one more.
    fn is_content(&mut self, at: usize, depth: u32) -> Result<Outcome<bool>> {
        let known = self.contents.get(&at).copied();
        if depth + known.map_or(1, |known| known.spent.depth) > MAX_DEPTH {
            return Err(exceeded("inline images"));
        }
        if let Some(known) = known {
            return Ok(known);
        }
        let mut spent = Spent::default();
        let found = self.reads_as_content(at, depth, &mut spent)?;
        spent.depth += 1;
        let outcome = Outcome { found, spent };
        self.contents.insert(at, outcome);
        Ok(outcome)
    }

    fn reads_as_content(&mut self, at: usize, depth: u32, spent: &mut Spent) -> Result<bool> {
        let mut start = at;
        let mut operators = 0;
        loop {
            let (read, stop) = self.operators_from(start, &mut operators);
            self.spend(spent, read - start)?;
            match stop {
                Stop::End => return Ok(false),
                Stop::Content(content) => return Ok(content),
                Stop::Image { kept } => {
                    let image = self.image(read, depth + 1)?;
                    spent.add(image.spent)?;
                    match image.found.filter(|_| kept) {
                        None => return Ok(false),
                        Some(_) if operators >= OPERATORS => return Ok(true),
                        Some(end) => start = end,
                    }
                    operators += 1;
                }
            }
        }
    }

    /// Count in `operators` those read from `start`, up to an image or to what settles whether
    /// they are content; and where that is.
    fn operators_from(&self, start: usize, operators: &mut usize) -> (usize, Stop) {
        let mut instructions = UntypedIter::new(&self.plain[start..]);
        let mut last = start;
        while let Some(instruction) = instructions.next() {
            let Some((operator, end)) = self.operator(&instruction) else {
                break;
            };
            last = end;
            if *operator == *b"BI" {
                let kept = has_room(&instruction);
                return (end, Stop::Image { kept });
            }
            if ends_reading(&operator, &instruction) {
                return (end, Stop::Content(false));
            }
            if *operators >= OPERATORS || shows_text(&operator, &instruction) {
                return (end, Stop::Content(true));
            }
            *operators += 1;
        }
        (last + self.read_for_none(last), Stop::End)
    }

    /// The bytes read from `at` to find no operator there.
    fn read_for_none(&self, at: usize) -> usize {
        let mut reader = Reader::new(&self.plain);
        reader.jump(at);
        let mut in_vain = 0;
        loop {
            reader.skip_white_spaces_and_comments();
            if reader.skip::<Object<'_>>(true).is_some() {
                continue;
            }
            in_vain += read_in_vain(&reader);
            let start = reader.peek_byte();
            let is_operator = reader.skip::<Operator<'_>>(true).is_some();
            let goes_on = match start {
                // What starts as a number and is none is passed over, as are these.
                Some(b'.' | b'+' | b'-' | b'0'..=b'9') => is_operator,
                Some(b')' | b']' | b'{' | b'}') => reader.read_byte().is_some(),
                Some(b'>') if reader.peek_bytes(2) != Some(b">>") => reader.read_byte().is_some(),
                _ => false,
            };
            if !goes_on {
                return reader.offset() - at + in_vain;
            }
        }
    }

    /// Where the dictionary of an image, from the end of its `BI`, ends, past its `ID`; and the
    /// bytes read to know, whether it has one or not.
    fn dictionary_end(&self, at: usize) -> (Option<usize>, usize) {
        let mut reader = Reader::new(self.data.get(at..).unwrap_or_default());
        loop {
            reader.skip_white_spaces_and_comments();
            if reader.forward_tag(b"ID").is_some() {
                return (Some(at + reader.offset()), reader.offset());
            }
            if reader.read_without_context::<Name<'_>>().is_none() {
                return (None, reader.offset());
            }
            reader.skip_white_spaces_and_comments();
            if reader.read_without_context::<Object<'_>>().is_none() {
                return (None, reader.offset() + read_in_vain(&reader));
            }
        }
    }

    fn find(&self, written: &[u8], from: usize) -> Option<usize> {
        memmem::find(self.data.get(from..)?, written).map(|found| from + found)
    }

    /// Count `bytes` read, in `spent` and in what was spent here.
    fn spend(&mut self, spent: &mut Spent, bytes: usize) -> Result<()> {
        let cost = u64::try_from(bytes).unwrap_or(u64::MAX);
        spent.read(cost)?;
        if self.spent.cost >= self.next_look {
            self.next_look = self.spent.cost.saturating_add(CLOCK_EVERY);
            self.limits.check_time()?;
        }
        self.spent.read(cost)
    }
}

/// Why operators are read no further.
enum Stop {
    Image {
        kept: bool,
    },
    /// They are content, or not.
    Content(bool),
    /// There is no other.
    End,
}

fn has_room(instruction: &Instruction<'_, '_>) -> bool {
    instruction.operands().count() < MAX_OPERANDS
}

/// Whether the last `count` operands of `instruction` are all `of_kind`.
fn last_are(
    instruction: &Instruction<'_, '_>,
    count: usize,
    of_kind: fn(&Object<'_>) -> bool,
) -> bool {
    let operands = instruction.operands().count();
    operands >= count && instruction.operands().skip(operands - count).all(of_kind)
}

fn is_number(operand: &Object<'_>) -> bool {
    matches!(operand, Object::Number(_))
}

fn is_string(operand: &Object<'_>) -> bool {
    matches!(operand, Object::String(_))
}

/// Whether hayro reads no further: a path operator without its operands.
fn ends_reading(operator: &[u8], instruction: &Instruction<'_, '_>) -> bool {
    let takes = match operator {
        b"m" | b"l" => 2,
        b"v" | b"y" | b"re" => 4,
        b"c" => 6,
        _ => return false,
    };
    !last_are(instruction, takes, is_number)
}

fn shows_text(operator: &[u8], instruction: &Instruction<'_, '_>) -> bool {
    match operator {
        b"Tj" | b"'" => last_are(instruction, 1, is_string),
        b"TJ" => last_are(instruction, 1, |o| matches!(o, Object::Array(_))),
        b"\"" => {
            let operands = instruction.operands().count();
            last_are(instruction, 1, is_string)
                && operands >= 3
                && instruction
                    .operands()
                    .skip(operands - 3)
                    .take(2)
                    .all(is_number)
        }
        _ => false,
    }
}

pub(super) fn is_blank(byte: u8) -> bool {
    matches!(byte, b'\0' | b'\t' | b'\n' | b'\x0c' | b'\r' | b' ')
}

/// Looks for a byte that is not ASCII outside of strings: what follows is still image data.
struct Binary {
    at: usize,
    strings: usize,
    escaped: bool,
    found: bool,
}

impl Binary {
    fn new(at: usize) -> Self {
        Self {
            at,
            strings: 0,
            escaped: false,
            found: false,
        }
    }

    fn found_before(&mut self, data: &[u8], end: usize) -> bool {
        while !self.found && self.at < end {
            let byte = data[self.at];
            if self.strings > 0 {
                match byte {
                    _ if self.escaped => self.escaped = false,
                    b'\\' => self.escaped = true,
                    b'(' => self.strings += 1,
                    b')' => self.strings -= 1,
                    _ => {}
                }
            } else if byte == b'(' {
                self.strings = 1;
            }
            self.found = self.strings == 0 && !byte.is_ascii();
            self.at += 1;
        }
        self.found
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use std::borrow::Cow;

    use super::*;

    /// Where hayro ends the images of `data`: past their `EI`, before the blanks.
    fn hayro_images_of(data: &[u8]) -> Vec<usize> {
        let mut instructions = UntypedIter::new(data);
        let mut ends = Vec::new();
        while let Some(instruction) = instructions.next() {
            if let Some(Object::Stream(image)) = instruction.operands().last()
                && let Cow::Borrowed(image) = image.raw_data()
            {
                // An empty image may lie anywhere.
                ends.push(super::super::end_in(data, image).unwrap() + 2);
            }
        }
        ends
    }

    /// The search is worth what it has in common with hayro's: the same ends, on content made of
    /// what makes them hard to find.
    #[test]
    fn images_end_where_hayro_ends_them() {
        const PARTS: [&[u8]; 36] = [
            b"BI /W 1 /H 1 ID ",
            b"BI /W 1 /H 1 ID x EI ",
            b"BI ID a EI\n",
            b"B#49 /W 1 ID\r\n",
            b"BI /W (EI ) /H <</A [1 ID]>> ID ",
            b"BI /W ",
            b"BI",
            b"ID ",
            b"EI ",
            b"EI ",
            b"EI",
            b"EI\n",
            b"Q ",
            b"q ",
            b"n ",
            b"(a) Tj ",
            b"(EI ) Tj ",
            b"5 Tj ",
            b"[(a)] TJ ",
            b"1 2 (a) \" ",
            b"(a) ' ",
            b"1 2 m ",
            b"1 m ",
            b"1 2 3 4 re ",
            b"\x80",
            b"(\x80 ",
            b") ",
            b"\\",
            b"% EI ",
            b"\n",
            b"/EI ",
            b"<45> ",
            b"x ",
            b"T#6a ",
            b"1 1 1 1 1 1 1 1 1 1 1 ",
            b"n n n n n n n n n n n n n n n n n n n ",
        ];
        let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next = |below: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            usize::try_from(state >> 33).unwrap() % below
        };
        let mut images = 0;
        for _ in 0..20_000 {
            let data: Vec<u8> = (0..=next(24))
                .flat_map(|_| PARTS[next(PARTS.len())])
                .copied()
                .collect();
            let (found, _) = images_of(&data, &Limits::default()).unwrap();
            let found: Vec<usize> = found
                .into_iter()
                .map(|end| data[..end].len() - blanks_before(&data[..end]))
                .collect();
            let expected = hayro_images_of(&data);
            assert_eq!(found, expected, "{}", data.escape_ascii());
            images += found.len();
        }
        assert!(images > 10_000, "{images}");
    }

    fn blanks_before(data: &[u8]) -> usize {
        data.iter().rev().take_while(|b| is_blank(**b)).count()
    }

    #[test]
    fn images_whose_end_takes_too_long_to_find_are_refused() {
        // The time doubles with each image.
        let doubling = b"BI /W 1 /H 1 ID a EI EI ";
        assert!(check(&doubling.repeat(10), &Limits::default()).is_ok());
        assert!(check(&doubling.repeat(40), &Limits::default()).is_err());
        assert!(check(&doubling.repeat(100_000), &Limits::default()).is_err());
        // One call in the other for each image.
        let mut nested = b"q BI /W 1 /H 1 /BPC 8 /CS /G ID x EI Q %EI\n".repeat(12_000);
        nested.extend_from_slice(b"(x) Tj");
        assert!(check(&nested, &Limits::default()).is_err());
        // Each end looked for through all those that follow.
        let mut each = b"BI /W 1 /H 1 ID ".to_vec();
        each.extend(b"EI ".repeat(40_000));
        each.extend_from_slice(b"\x80 EI Q");
        assert!(check(&each, &Limits::default()).is_err());
    }

    /// Thousands of images, as maps and scanned pages have them.
    #[test]
    fn a_deadline_passed_ends_the_search() {
        let limits = Limits::default().timeout(std::time::Duration::ZERO);
        let passed = check(b"BI /W 1 /H 1 ID a EI ", &limits);
        assert!(matches!(passed, Err(crate::Error::Timeout)));
    }

    #[test]
    fn many_images_are_no_trouble() {
        let mut data =
            b"q 1 0 0 1 0 0 cm BI /W 2 /H 2 /BPC 8 /CS /G ID \x80EI\x81 EI Q\n".repeat(20_000);
        assert!(check(&data, &Limits::default()).is_ok());
        data = b"BI /W 1 /H 1 ID a EI BT (THEIR) Tj ET\n".repeat(20_000);
        assert!(check(&data, &Limits::default()).is_ok());
    }
}
