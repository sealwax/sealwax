//! A light reading of content streams: where each operator and its operands lie, so that a
//! stream can be rewritten around some of them before hayro interprets it.

use std::borrow::Cow;

use hayro_interpret::hayro_syntax::content::UntypedIter;
use hayro_interpret::hayro_syntax::object::{Array, Object};

/// An operator of a content stream: from its first operand to its end.
pub(crate) struct Op {
    pub(crate) start: usize,
    pub(crate) operator: std::ops::Range<usize>,
    pub(crate) end: usize,
}

fn is_white(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | b'\n' | b'\x0C' | b'\0')
}

fn is_regular(b: u8) -> bool {
    !is_white(b) && !b"()<>[]{}/%".contains(&b)
}

fn skip_string(data: &[u8], mut at: usize) -> usize {
    let mut depth = 0usize;
    while at < data.len() {
        match data[at] {
            b'\\' => at += 1,
            b'(' => depth += 1,
            b')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return at + 1;
                }
            }
            _ => {}
        }
        at += 1;
    }
    data.len()
}

/// The end of the inline image whose `BI` is at `at`, past its `EI`: the one hayro takes, `EI` may
/// come in its data too. The end of `data` when it finds none, and draws nothing more.
fn inline_image_end(data: &[u8], at: usize) -> usize {
    let mut instructions = UntypedIter::new(&data[at..]);
    let image = instructions
        .next()
        .and_then(|instruction| match instruction.operands().last() {
            Some(Object::Stream(image)) => Some(image.raw_data()),
            _ => None,
        });
    let Some(Cow::Borrowed(image)) = image else {
        return data.len();
    };
    // Where the image lies in `data`, which it is a part of.
    let start = (image.as_ptr() as usize).saturating_sub(data.as_ptr() as usize);
    (start + image.len() + b"EI".len()).min(data.len())
}

/// The end of the word at `start`. A point without digits is one of its own, a 0 for hayro, which
/// the operator after it may be glued to.
fn word_end(data: &[u8], start: usize) -> usize {
    let length =
        |of: &[u8], part: fn(u8) -> bool| of.iter().position(|b| !part(*b)).unwrap_or(of.len());
    let word = &data[start..];
    let word = &word[..length(word, is_regular)];
    let signs = length(word, |b| matches!(b, b'+' | b'-'));
    match word[signs..] {
        [b'.', next, ..] if !next.is_ascii_digit() => start + signs + 1,
        _ => start + word.len(),
    }
}

/// The operators of `data`.
pub(crate) fn operators(data: &[u8]) -> Vec<Op> {
    let mut ops = Vec::new();
    let mut operands: Option<usize> = None;
    // The arrays and dictionaries open, by how each starts. A word inside one is an operand, as
    // readers take it: `[(a) 0 Tc (b)] TJ` is one `TJ`.
    let mut open: Vec<u8> = Vec::new();
    let mut at = 0;
    loop {
        while at < data.len() && is_white(data[at]) {
            at += 1;
        }
        if data.get(at) == Some(&b'%') {
            while at < data.len() && !matches!(data[at], b'\r' | b'\n') {
                at += 1;
            }
            continue;
        }
        let Some(&b) = data.get(at) else {
            break;
        };
        let start = at;
        let mut operator = false;
        match b {
            b'(' => at = skip_string(data, at),
            b'<' if data.get(at + 1) == Some(&b'<') => {
                open.push(b);
                at += 2;
            }
            b'<' => {
                at = data[at..]
                    .iter()
                    .position(|c| *c == b'>')
                    .map_or(data.len(), |p| at + p + 1);
            }
            b'>' if data.get(at + 1) == Some(&b'>') => {
                open.pop_if(|start| *start == b'<');
                at += 2;
            }
            b'[' => {
                open.push(b);
                at += 1;
            }
            b']' => {
                open.pop_if(|start| *start == b'[');
                at += 1;
            }
            b'/' => {
                at += 1;
                while at < data.len() && is_regular(data[at]) {
                    at += 1;
                }
            }
            _ if !is_regular(b) => at += 1,
            _ => {
                at = word_end(data, start);
                let word = &data[start..at];
                operator = open.is_empty()
                    && !(b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.'))
                    && !matches!(word, b"true" | b"false" | b"null");
            }
        }
        if !operator {
            operands.get_or_insert(start);
            continue;
        }
        let word = start..at;
        if *unescaped(&data[word.clone()]) == *b"BI" {
            at = inline_image_end(data, start);
        }
        ops.push(Op {
            start: operands.take().unwrap_or(start),
            operator: word,
            end: at,
        });
    }
    ops
}

/// How deep arrays and dictionaries are followed in [`object_end`]: past that, the rest of the
/// data is taken as the object.
const MAX_NESTING: usize = 64;

/// Past the white space and comments from `at`.
fn skip_white(data: &[u8], mut at: usize) -> usize {
    while at < data.len() {
        if is_white(data[at]) {
            at += 1;
        } else if data[at] == b'%' {
            while at < data.len() && !matches!(data[at], b'\r' | b'\n') {
                at += 1;
            }
        } else {
            break;
        }
    }
    at
}

/// The end of the object at `at` (after white space): a string, a dictionary or an array whole,
/// else a name, a number or a keyword; a stray delimiter is an object of one byte.
pub(crate) fn object_end(data: &[u8], at: usize) -> usize {
    nested_end(data, skip_white(data, at), 0)
}

fn nested_end(data: &[u8], mut at: usize, depth: usize) -> usize {
    let Some(&first) = data.get(at) else {
        return data.len();
    };
    let close: &[u8] = match first {
        b'(' => return skip_string(data, at),
        b'<' if data.get(at + 1) == Some(&b'<') => {
            at += 2;
            b">>"
        }
        b'<' => {
            return data[at..]
                .iter()
                .position(|b| *b == b'>')
                .map_or(data.len(), |p| at + p + 1);
        }
        b'[' => {
            at += 1;
            b"]"
        }
        b'/' => {
            at += 1;
            while at < data.len() && is_regular(data[at]) {
                at += 1;
            }
            return at;
        }
        b if is_regular(b) => {
            while at < data.len() && is_regular(data[at]) {
                at += 1;
            }
            return at;
        }
        _ => return at + 1,
    };
    if depth >= MAX_NESTING {
        return data.len();
    }
    loop {
        at = skip_white(data, at);
        if at >= data.len() {
            return data.len();
        }
        if data[at..].starts_with(close) {
            return at + close.len();
        }
        at = nested_end(data, at, depth + 1);
    }
}

/// An entry of a dictionary written in a content stream: its key (escapes read), the range from
/// the key to the end of the value, and the value's.
pub(crate) struct Entry {
    pub(crate) key: Vec<u8>,
    pub(crate) whole: std::ops::Range<usize>,
    pub(crate) value: std::ops::Range<usize>,
}

/// The entries of the dictionary at `at` in `data` (after white space), and where it lies;
/// `None` when no dictionary starts there.
pub(crate) fn dict_entries(data: &[u8], at: usize) -> Option<(Vec<Entry>, std::ops::Range<usize>)> {
    let mut at = skip_white(data, at);
    if !data[at..].starts_with(b"<<") {
        return None;
    }
    let start = at;
    let end = object_end(data, at);
    at += 2;
    let mut entries = Vec::new();
    loop {
        at = skip_white(data, at);
        if at >= end || data[at..].starts_with(b">>") {
            break;
        }
        let key_end = nested_end(data, at, 1);
        if data[at] != b'/' {
            at = key_end;
            continue;
        }
        let value_start = skip_white(data, key_end);
        let value_end = nested_end(data, value_start, 1).min(end);
        entries.push(Entry {
            key: name(&data[at + 1..key_end]),
            whole: at..value_end,
            value: value_start..value_end,
        });
        at = value_end;
    }
    Some((entries, start..end))
}

/// The last name operand of `op`, without its `/`.
pub(crate) fn name_operand<'d>(data: &'d [u8], op: &Op) -> Option<&'d [u8]> {
    let operands = &data[op.start..op.operator.start];
    let slash = operands.iter().rposition(|b| *b == b'/')?;
    let name = &operands[slash + 1..];
    let end = name
        .iter()
        .position(|b| !is_regular(*b))
        .unwrap_or(name.len());
    Some(&name[..end])
}

/// An operand of a content-stream operator, as far as rewriting text needs: numbers, names,
/// strings (their bytes, escapes read), arrays of those.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Operand {
    Number(f64),
    Name(Vec<u8>),
    String(Vec<u8>),
    Array(Vec<Operand>),
    /// A dictionary, a boolean, `null`: what text never needs.
    Other,
}

/// The operator of `op`, its `#xx` escapes read, as hayro reads them in an operator too.
pub(crate) fn operator<'d>(data: &'d [u8], op: &Op) -> Cow<'d, [u8]> {
    unescaped(&data[op.operator.clone()])
}

fn unescaped(word: &[u8]) -> Cow<'_, [u8]> {
    if word.contains(&b'#') {
        Cow::Owned(name(word))
    } else {
        Cow::Borrowed(word)
    }
}

/// The operands `op` takes, read by hayro so that they are those it draws with: it skips stray
/// delimiters, and starts again after a word that is no operand (`null`, `12abc`). None when it
/// reads no such operator there.
pub(crate) fn operands(data: &[u8], op: &Op) -> Vec<Operand> {
    let operator = operator(data, op);
    let mut found = Vec::new();
    let mut instructions = UntypedIter::new(&data[op.start..op.operator.end]);
    while let Some(instruction) = instructions.next() {
        if **instruction.operator == *operator {
            found = instruction.operands().map(operand).collect();
        }
    }
    found.drain(..found.len().saturating_sub(taken(&operator)));
    found
}

/// How many operands `operator` takes, the last ones: hayro ignores those before them.
fn taken(operator: &[u8]) -> usize {
    match operator {
        b"cm" | b"Tm" | b"c" | b"d1" => 6,
        b"re" | b"v" | b"y" => 4,
        b"\"" => 3,
        b"m" | b"l" | b"Td" | b"TD" | b"Tf" => 2,
        b"Tc" | b"Tw" | b"Tz" | b"TL" | b"Ts" | b"Tr" | b"w" | b"J" | b"j" | b"M" | b"gs"
        | b"Do" | b"Tj" | b"TJ" | b"'" => 1,
        _ => usize::MAX,
    }
}

fn operand(object: &Object<'_>) -> Operand {
    match object {
        Object::Array(items) => Operand::Array(array_items(items)),
        other => scalar(other),
    }
}

/// The items of an array; an array in it is nothing text needs.
fn array_items(items: &Array<'_>) -> Vec<Operand> {
    items
        .iter::<Object<'_>>()
        .map(|item| scalar(&item))
        .collect()
}

fn scalar(object: &Object<'_>) -> Operand {
    match object {
        Object::Number(number) => Operand::Number(number.as_f64()),
        Object::Name(name) => Operand::Name(name.to_vec()),
        Object::String(text) => Operand::String(text.as_bytes().to_vec()),
        _ => Operand::Other,
    }
}

/// A name's bytes, its `#xx` escapes read.
fn name(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len());
    let mut at = 0;
    while at < raw.len() {
        if raw[at] == b'#'
            && let Some(value) = raw
                .get(at + 1..at + 3)
                .and_then(|h| std::str::from_utf8(h).ok())
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(value);
            at += 3;
        } else {
            out.push(raw[at]);
            at += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::{Operand, dict_entries, object_end, operands, operators};

    fn read(data: &[u8]) -> Vec<Operand> {
        operands(data, operators(data).last().unwrap())
    }

    #[test]
    fn operands_are_read_with_their_escapes() {
        assert_eq!(
            read(b"[(a\\(b\\)\\101\\\n c) -120 <48 6> /F#31] 12.5 x"),
            vec![
                Operand::Array(vec![
                    Operand::String(b"a(b)A c".to_vec()),
                    Operand::Number(-120.0),
                    Operand::String(vec![0x48, 0x60]),
                    Operand::Name(b"F1".to_vec()),
                ]),
                Operand::Number(12.5),
            ]
        );
        assert_eq!(
            read(b"/Span <</MCID 3>> BDC"),
            vec![Operand::Name(b"Span".to_vec()), Operand::Other]
        );
    }

    #[test]
    fn an_inline_image_ends_where_hayro_ends_it() {
        let words = |data: &[u8]| -> Vec<Vec<u8>> {
            operators(data)
                .iter()
                .map(|op| data[op.start..op.end].to_vec())
                .collect()
        };
        let image = b"BI /W 4 /H 1 /BPC 8 /CS /G ID \xff EI \xfe\x00 ( EI";
        let data = [&b"q "[..], image, b" Q (a) Tj"].concat();
        assert_eq!(words(&data), [&b"q"[..], image, b"Q", b"(a) Tj"]);
        // Without an end, it is all there is.
        let data = b"q BI /W 1 /H 1 ID aaaa Q (a) Tj";
        assert_eq!(words(data), [&b"q"[..], &data[2..]]);
    }

    #[test]
    fn an_operator_takes_the_operands_next_to_it() {
        let moved = [Operand::Number(3.0), Operand::Number(4.0)];
        for data in [
            &b"3 4 Td"[..],
            b"1 2 3 4 Td",
            b") 3 } 4 > Td",
            b"1 null 3 4 Td",
            b"1 12abc 3 4 Td",
            b"3 4 T#64",
        ] {
            assert_eq!(read(data), moved, "{}", String::from_utf8_lossy(data));
        }
        // More than hayro reads: it stops there.
        assert_eq!(read(&[b"1 ".repeat(40), b"Td".to_vec()].concat()), []);
    }

    #[test]
    fn a_dictionary_is_read_entry_by_entry() {
        let data = b"/Span << /ActualText (a >> \\) b) /K [1 <</X 2>> [3]] %>>\n/A#6Ct <41> /MCID 7 >> rest";
        let (entries, range) = dict_entries(data, object_end(data, 0)).unwrap();
        let keys: Vec<&[u8]> = entries.iter().map(|e| e.key.as_slice()).collect();
        assert_eq!(keys, [&b"ActualText"[..], b"K", b"Alt", b"MCID"]);
        assert_eq!(&data[entries[0].value.clone()], b"(a >> \\) b)");
        assert_eq!(&data[entries[1].value.clone()], b"[1 <</X 2>> [3]]");
        assert_eq!(&data[entries[3].value.clone()], b"7");
        assert_eq!(&data[range.end..], b" rest");
        assert!(dict_entries(b"/Span /MC0", 5).is_none());
    }

    #[test]
    fn nesting_too_deep_takes_the_rest() {
        let mut data = b"<< /K ".to_vec();
        data.extend(std::iter::repeat_n(b'[', 1 << 20));
        assert_eq!(object_end(&data, 0), data.len());
        let (entries, _) = dict_entries(&data, 0).unwrap();
        assert_eq!(entries.len(), 1);
    }
}
