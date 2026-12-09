//! What a stream decodes to, its filters read as hayro reads them.

use std::borrow::Cow;

use hayro_syntax::Filter;
use hayro_syntax::object::{Array, Dict, Name, Object, Stream};

use super::{Limits, exceeded};
use crate::decode::{Step, decoded, decoded_size};
use crate::error::Result;

/// The most bytes one byte of `FlateDecode` data decodes to: a 258-byte match in under two bits.
const DEFLATE_RATIO: u64 = 1032;
/// The most bytes one byte of `LZWDecode` data decodes to: a 12-bit code for a string of up to
/// 3,838 bytes.
const LZW_RATIO: u64 = 2560;

impl Limits {
    /// Check that `stream` decodes to at most [`Limits::max_stream_bytes`], at every stage of its
    /// filters, before anything decodes it whole: a stream whose filters cannot reach the bound
    /// is not decoded; another is decoded as a stream, without keeping its bytes, each stage
    /// stopped past the bound. An image filter last is bounded by the pixels its dictionary
    /// declares, and a fax by those its parameters do ([`Limits::max_image_pixels`]); anywhere
    /// else, the stream is refused. The symbols a JBIG2 image shares are a stream, checked too.
    ///
    /// # Errors
    /// [`Error::LimitExceeded`](crate::Error::LimitExceeded).
    pub fn check_stream(&self, stream: &Stream<'_>) -> Result<()> {
        self.check_stream_within(stream, self.max_stream_bytes)
            .map(|_| ())
    }

    /// As [`Limits::check_stream`] with bound `at_most`; returns the bytes counted, if counted.
    pub(super) fn check_stream_within(
        &self,
        stream: &Stream<'_>,
        at_most: u64,
    ) -> Result<Option<u64>> {
        let filters = filters(stream)?;
        for (filter, parameters) in &filters {
            match filter {
                Filter::CcittFaxDecode => self.check_fax(stream, parameters)?,
                Filter::Jbig2Decode => {
                    if let Some(shared) = parameters.get::<Stream<'_>>(b"JBIG2Globals") {
                        self.check_data(&shared, self.max_stream_bytes)?;
                    }
                }
                _ => {}
            }
        }
        self.check_data(stream, at_most)
    }

    fn check_data(&self, stream: &Stream<'_>, at_most: u64) -> Result<Option<u64>> {
        if most_bytes(stream) <= at_most {
            return Ok(None);
        }
        self.count(stream, at_most).map(Some)
    }

    /// The bytes `stream` decodes to, at most `at_most`.
    pub(super) fn count(&self, stream: &Stream<'_>, at_most: u64) -> Result<u64> {
        self.check_time()?;
        self.count_data(stream, &stream.raw_data(), at_most)
    }

    /// The bytes the filters of `stream` decode `data` to, at most `at_most`.
    pub(super) fn count_data(&self, stream: &Stream<'_>, data: &[u8], at_most: u64) -> Result<u64> {
        decoded_size(data, &steps(&filters(stream)?)?, at_most).ok_or(exceeded("max_stream_bytes"))
    }

    /// Check the pixels of a fax, a byte each once decoded: its parameters give their number, not
    /// the dictionary of the image.
    fn check_fax(&self, stream: &Stream<'_>, parameters: &Dict<'_>) -> Result<()> {
        let (columns, rows) = fax_size(stream, parameters);
        let rows = match rows {
            // As many as its data hold, of a bit at least.
            0 => most_bytes(stream).saturating_mul(8),
            rows => u64::from(rows),
        };
        if u64::from(columns).saturating_mul(rows) > self.max_image_pixels {
            return Err(exceeded("max_image_pixels"));
        }
        Ok(())
    }

    /// The columns and rows of `image`, when it is a fax: it is decoded to those, whatever its
    /// dictionary declares. Not a stable interface.
    #[doc(hidden)]
    pub fn fax(&self, image: &Stream<'_>) -> Result<Option<(u32, u32)>> {
        Ok(match filters(image)?.last() {
            Some((Filter::CcittFaxDecode, parameters)) => {
                self.check_fax(image, parameters)?;
                Some(fax_size(image, parameters))
            }
            _ => None,
        })
    }

    /// The symbols JBIG2 image `image` shares with others, decoded. Not a stable interface.
    #[doc(hidden)]
    pub fn jbig2_globals<'a>(&self, image: &Stream<'a>) -> Result<Option<Cow<'a, [u8]>>> {
        let filters = filters(image)?;
        let shared = match filters.last() {
            Some((Filter::Jbig2Decode, parameters)) => {
                parameters.get::<Stream<'a>>(b"JBIG2Globals")
            }
            _ => None,
        };
        let Some(shared) = shared else {
            return Ok(None);
        };
        self.check_data(&shared, self.max_stream_bytes)?;
        Ok(shared.decoded_data().ok())
    }

    /// What the image filter of `stream`, its last, reads: its data, decoded by the filters
    /// before that one.
    ///
    /// # Errors
    /// [`Error::LimitExceeded`](crate::Error::LimitExceeded) when they decode to more than
    /// [`Limits::max_stream_bytes`], or when one has a predictor, which is not undone here.
    pub fn image_data<'a>(&self, stream: &Stream<'a>) -> Result<Cow<'a, [u8]>> {
        let raw = stream.raw_data();
        let filters = filters(stream)?;
        let steps = steps(&filters)?;
        if steps.is_empty() {
            return Ok(raw);
        }
        let predicts = |parameters: &Dict<'_>| {
            parameters
                .get::<i64>(b"Predictor")
                .is_some_and(|predictor| predictor > 1)
        };
        if filters.iter().any(|(_, parameters)| predicts(parameters)) {
            return Err(exceeded("max_stream_bytes"));
        }
        decoded(&raw, &steps, self.max_stream_bytes)
            .map(Cow::Owned)
            .ok_or(exceeded("max_stream_bytes"))
    }
}

/// The most bytes the data of `stream` can decode to, without decoding them. Images are bounded
/// by their pixels.
pub(super) fn most_bytes(stream: &Stream<'_>) -> u64 {
    let raw = u64::try_from(stream.raw_data().len()).unwrap_or(u64::MAX);
    stream.filters().iter().fold(raw, |most, filter| {
        most.saturating_mul(match filter {
            Filter::FlateDecode => DEFLATE_RATIO,
            Filter::LzwDecode => LZW_RATIO,
            Filter::RunLengthDecode => 64,
            Filter::Ascii85Decode => 4,
            _ => 1,
        })
    })
}

/// The filters of `stream`, each with its parameters. hayro keeps both to itself: those of a
/// single name are a dictionary, those of an array an array, and nothing else.
fn filters<'a>(stream: &Stream<'a>) -> Result<Vec<(Filter, Dict<'a>)>> {
    let dict = stream.dict();
    let name = |key: &[u8]| dict.get::<Name<'a>>(key);
    let array = |key: &[u8]| dict.get::<Array<'a>>(key);
    let single = name(b"F").or_else(|| name(b"Filter"));
    let filters = match single.and_then(|name| filter(&name)) {
        Some(filter) => {
            let parameters = dict
                .get::<Dict<'a>>(b"DP")
                .or_else(|| dict.get::<Dict<'a>>(b"DecodeParms"));
            vec![(filter, parameters.unwrap_or_default())]
        }
        None => {
            let names = array(b"F").or_else(|| array(b"Filter"));
            let mut parameters = array(b"DP")
                .or_else(|| array(b"DecodeParms"))
                .map(|all| all.iter::<Object<'a>>());
            let mut filters = Vec::new();
            for name in names.iter().flat_map(Array::iter::<Name<'a>>) {
                let parameters = match parameters.as_mut().and_then(Iterator::next) {
                    Some(Object::Dict(parameters)) => parameters,
                    _ => Dict::default(),
                };
                filters.extend(filter(&name).map(|filter| (filter, parameters)));
            }
            filters
        }
    };
    // What hayro reads otherwise cannot be bounded.
    let read = filters.iter().map(|(filter, _)| *filter);
    if !read.eq(stream.filters()) {
        return Err(exceeded("max_stream_bytes"));
    }
    Ok(filters)
}

fn filter(name: &[u8]) -> Option<Filter> {
    Some(match name {
        b"ASCIIHexDecode" | b"AHx" => Filter::AsciiHexDecode,
        b"ASCII85Decode" | b"A85" => Filter::Ascii85Decode,
        b"LZWDecode" | b"LZW" => Filter::LzwDecode,
        b"FlateDecode" | b"Fl" => Filter::FlateDecode,
        b"RunLengthDecode" | b"RL" => Filter::RunLengthDecode,
        b"CCITTFaxDecode" | b"CCF" => Filter::CcittFaxDecode,
        b"JBIG2Decode" => Filter::Jbig2Decode,
        b"DCTDecode" | b"DCT" => Filter::DctDecode,
        b"JPXDecode" => Filter::JpxDecode,
        b"Crypt" => Filter::Crypt,
        _ => return None,
    })
}

/// Those of `filters` decoded here: all but an image filter at the end.
fn steps(filters: &[(Filter, Dict<'_>)]) -> Result<Vec<Step>> {
    let mut steps = Vec::with_capacity(filters.len());
    for (index, (filter, parameters)) in filters.iter().enumerate() {
        steps.push(match filter {
            Filter::FlateDecode => Step::Flate,
            Filter::LzwDecode => Step::Lzw {
                // The codes widen early unless told otherwise.
                early_change: parameters.get::<u8>(b"EarlyChange") != Some(0),
            },
            Filter::RunLengthDecode => Step::RunLength,
            Filter::Ascii85Decode => Step::Ascii85,
            Filter::AsciiHexDecode => Step::AsciiHex,
            // `raw_data` is already decrypted.
            Filter::Crypt if index == 0 => continue,
            // An image filter, last, decodes to the pixels of the image, bounded apart.
            // Elsewhere in a chain it is nothing sealwax can bound.
            _ if index + 1 == filters.len() => continue,
            _ => return Err(exceeded("max_stream_bytes")),
        });
    }
    Ok(steps)
}

/// The columns and rows fax `stream` is decoded to: no row when nothing tells how many.
fn fax_size(stream: &Stream<'_>, parameters: &Dict<'_>) -> (u32, u32) {
    let columns = parameters.get::<usize>(b"Columns").unwrap_or(1728);
    // As hayro cuts it.
    #[allow(clippy::cast_possible_truncation)]
    let columns = columns as u32;
    let height = side(stream.dict(), b"H", b"Height").unwrap_or(0);
    let rows = parameters.get::<u32>(b"Rows").unwrap_or(0);
    (columns, if height > 0 { height } else { rows })
}

/// A side of an image, as hayro reads it: by its short name first, in the content or not.
pub(super) fn side(image: &Dict<'_>, short: &[u8], long: &[u8]) -> Option<u32> {
    image.get::<u32>(short).or_else(|| image.get::<u32>(long))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use hayro_syntax::object::FromBytes as _;

    use super::*;

    const LITERALS: u32 = 300;

    /// Literals in LZW data whose codes widen `early` or not: read the other way, they are lost
    /// from there on.
    fn lzw(early: bool) -> Vec<u8> {
        let widens = if early { 254 } else { 255 };
        let codes = (0..LITERALS).map(|at| (at % 100, if at < widens { 9 } else { 10 }));
        let (mut bits, mut written) = (0_u32, 0);
        let mut out = Vec::new();
        for (code, width) in [(256, 9)]
            .into_iter()
            .chain(codes)
            .chain([(257, 10), (0, 7)])
        {
            bits = (bits << width) | code;
            written += width;
            while written >= 8 {
                written -= 8;
                out.push(u8::try_from((bits >> written) & 0xff).unwrap());
            }
        }
        out
    }

    /// The bytes hayro decodes the LZW data `early` to, and those counted.
    fn sizes(early: bool, entries: &str) -> (u64, u64) {
        let hex: String = lzw(early).iter().map(|b| format!("{b:02x}")).collect();
        let object = format!(
            "<< {entries} /Length {} >>\nstream\n{hex}>\nendstream",
            hex.len() + 1
        );
        let stream = Stream::from_bytes(object.as_bytes()).unwrap();
        let decoded = stream.decoded_data().map_or(0, |data| data.len());
        let counted = Limits::default().count(&stream, u64::MAX).unwrap();
        (u64::try_from(decoded).unwrap(), counted)
    }

    /// However filters and parameters are written, a stream counts what hayro decodes it to.
    #[test]
    fn filters_are_paired_with_the_parameters_hayro_gives_them() {
        let late = "<< /EarlyChange 0 >>";
        let mut met = [0, 0];
        for filters in [
            "/Filter [/AHx /LZW]",
            "/Filter [/Unknown /AHx /LZWDecode]",
            "/F [/AHx /LZW] /Filter /FlateDecode",
            "/F /Unknown /Filter [/AHx /LZW]",
            "/F [/AHx /LZW] /Filter [/AHx]",
        ] {
            for parameters in [
                String::new(),
                format!("/DecodeParms {late}"),
                format!("/DecodeParms [{late}]"),
                format!("/DecodeParms [null {late}]"),
                format!("/DecodeParms [null null {late}]"),
                format!("/DP {late} /DecodeParms [null {late}]"),
                format!("/DP [null << >>] /DecodeParms [null {late}]"),
                "/DecodeParms [null << /EarlyChange 256 >>]".to_owned(),
            ] {
                let entries = format!("{filters} {parameters}");
                for early in [false, true] {
                    let (decoded, counted) = sizes(early, &entries);
                    assert!(
                        counted >= decoded,
                        "{counted} < {decoded}: {early} {entries}"
                    );
                    met[usize::from(early)] += u32::from(decoded == u64::from(LITERALS));
                }
            }
        }
        // One of the two is read whole each time, but for the eight where a name, `/FlateDecode`,
        // comes before the array.
        assert!(met[0] > 0 && met[1] > 0, "{met:?}");
        assert_eq!(met[0] + met[1], 32, "{met:?}");
    }
}
