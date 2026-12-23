//! How much of a file is read to open it: objects written one in another are each read to their
//! end, which takes a time that grows with the square of the size of the file.

use hayro_syntax::object::{Array, Dict, String};
use hayro_syntax::reader::{Reader, Skippable as _};

use super::{Limits, exceeded};
use crate::error::Result;

/// How many times over a file may be read, and the bytes it may be besides.
const MAX_TIMES: u64 = 16;
const MAX_BESIDES: u64 = 1 << 30;
/// How many arrays and dictionaries one in another are looked into for what made their reading
/// fail. Past them, all the rest counts.
const MAX_LEVELS: usize = 8;
/// The bytes read between two looks at the clock.
const CLOCK_EVERY: u64 = 1 << 20;

/// The bytes read so far.
pub(super) struct Work<'d> {
    limits: &'d Limits,
    pub(super) read: u64,
    most: u64,
    next_look: u64,
}

impl<'d> Work<'d> {
    /// Reading a file of `size` bytes.
    pub(super) fn new(size: usize, limits: &'d Limits) -> Self {
        let most = as_u64(size)
            .saturating_mul(MAX_TIMES)
            .saturating_add(MAX_BESIDES);
        Self {
            limits,
            read: 0,
            most: if limits.bound_opening() {
                most
            } else {
                u64::MAX
            },
            next_look: 0,
        }
    }

    /// Whether what is found is to be bounded as well.
    pub(super) fn is_bounded(&self) -> bool {
        self.limits.bound_opening()
    }

    /// Count `bytes` read, and one for having looked.
    pub(super) fn read(&mut self, bytes: usize) -> Result<()> {
        self.read = self.read.saturating_add(as_u64(bytes)).saturating_add(1);
        if self.read >= self.next_look {
            self.next_look = self.read.saturating_add(CLOCK_EVERY);
            self.limits.check_time()?;
        }
        if self.read > self.most {
            return Err(exceeded("objects in objects"));
        }
        Ok(())
    }
}

pub(super) fn as_u64(size: usize) -> u64 {
    u64::try_from(size).unwrap_or(u64::MAX)
}

/// The bytes hayro read before it gave up on the object at `reader`, with those read here to tell:
/// what it could not read may be in an array or a dictionary, which may itself be in another.
pub(super) fn read_in_vain(reader: &Reader<'_>) -> usize {
    let mut reader = reader.clone();
    let mut starts = Vec::new();
    while starts.len() < MAX_LEVELS {
        let start = reader.offset();
        starts.push(start);
        // Called as such, these stay at the value that failed.
        let holds_others = match reader.peek_bytes(2) {
            Some(b"<<") => Dict::skip(&mut reader, false).is_none(),
            Some([b'[', _]) => Array::skip(&mut reader, false).is_none(),
            Some([b'(' | b'<', _]) => {
                // Up to what no string holds, or the end.
                let _ = String::skip(&mut reader, false);
                false
            }
            _ => false,
        };
        if !holds_others || reader.offset() == start {
            let end = reader.offset();
            return starts.iter().map(|start| end - start).sum();
        }
    }
    let end = reader.len();
    starts.iter().map(|start| end.saturating_sub(*start)).sum()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;
    use crate::error::Error;

    #[test]
    fn a_file_is_read_a_bounded_number_of_times() {
        let limits = Limits::default();
        let mut work = Work::new(1 << 20, &limits);
        work.read((16 << 20) + (1 << 30) - 1).unwrap();
        let passed = work.read(0);
        assert!(matches!(
            passed,
            Err(Error::LimitExceeded {
                what: "objects in objects"
            })
        ));
    }

    /// Only a string is read to the end for lack of its own.
    #[test]
    fn what_is_read_in_vain_ends_where_reading_failed() {
        // An object that starts with an n is null or nothing.
        let rest = " 1 ".repeat(100);
        for (object, read) in [
            ("no", 0),
            ("<<[no", 2 + 1 + 1),
            ("<< /A 1 /B <12no", 14 + 3),
            ("[ 1 [ (b) no", 10 + 6),
        ] {
            let data = format!("{object}{rest}");
            let reader = Reader::new(data.as_bytes());
            assert_eq!(read_in_vain(&reader), read, "{object}");
        }
        let data = format!("<< /A ({}", "x ".repeat(100));
        let read = read_in_vain(&Reader::new(data.as_bytes()));
        assert_eq!(read, data.len() + data.len() - 6);
    }
}
