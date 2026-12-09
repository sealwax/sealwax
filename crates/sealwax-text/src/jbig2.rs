//! What decoding a JBIG2 image takes: its data may draw as many regions as they like, each as large
//! as the image, and symbols no region shows.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use hayro_interpret::hayro_syntax::object::Stream;
use hayro_jbig2::{CancelHandle, DecodeSettings, Globals, Page};
use sealwax_core::{Error, Limits, Result};

/// The pixels the decoder works on between two checks.
const BETWEEN_CHECKS: u64 = 1 << 16;
/// How many times over the image the regions of ordinary data draw, at most.
const ORDINARY: u64 = 2;

/// The size of JBIG2 image `image`, of data `data`, and the pixels decoding it works on.
///
/// # Errors
/// [`Error::LimitExceeded`] for more than [`Limits::max_image_pixels`].
pub(crate) fn read(
    image: &Stream<'_>,
    data: &[u8],
    limits: &Limits,
) -> Result<Option<(u32, u32, u64)>> {
    let Ok(page) = Page::new_embedded(data, None, &DecodeSettings::default()) else {
        return Ok(None);
    };
    let (width, height) = (page.width(), page.height());
    let pixels = u64::from(width) * u64::from(height);
    let most = limits.max_image_pixels;
    let work = match regions(data) {
        _ if pixels > most => return Err(passed()),
        Some(regions) if regions <= pixels.saturating_mul(ORDINARY) => pixels,
        // Decoded a first time, as far as the bound.
        _ => measured(image, data, limits)?.max(pixels),
    };
    Ok(Some((width, height, work)))
}

fn passed() -> Error {
    Error::LimitExceeded {
        what: "max_image_pixels",
    }
}

/// The pixels decoding `data` works on, counted as it is decoded.
fn measured(image: &Stream<'_>, data: &[u8], limits: &Limits) -> Result<u64> {
    let checks = Arc::new(AtomicU64::new(0));
    let (seen, bounds) = (Arc::clone(&checks), *limits);
    let cancel = move || {
        let seen = seen.fetch_add(1, Ordering::Relaxed);
        seen.saturating_mul(BETWEEN_CHECKS) > bounds.max_image_pixels
            || bounds.check_time().is_err()
    };
    let settings = DecodeSettings {
        cancel: Some(CancelHandle::new(cancel)),
        ..DecodeSettings::default()
    };
    let shared = limits.jbig2_globals(image)?;
    // What the decoder cannot read, the renderer cannot either.
    let shared = shared.map(|shared| Globals::new(&shared, &settings));
    if let Ok(shared) = shared.transpose()
        && let Ok(page) = Page::new_embedded(data, shared.as_ref(), &settings)
    {
        let _ = page.decode();
    }
    limits.check_time()?;
    let work = checks
        .load(Ordering::Relaxed)
        .saturating_mul(BETWEEN_CHECKS);
    if work > limits.max_image_pixels.saturating_add(BETWEEN_CHECKS) {
        return Err(passed());
    }
    Ok(work)
}

/// The pixels of the regions of `data`, when these are all they hold: coded by themselves, each
/// pixel once. `None` for anything else.
fn regions(data: &[u8]) -> Option<u64> {
    let mut rest = data;
    let mut pixels: u64 = 0;
    while !rest.is_empty() {
        let (kind, length) = segment(&mut rest)?;
        let body = rest.split_off(..length)?;
        match kind {
            // Immediate generic regions.
            38 | 39 => {
                let mut body = body;
                let (width, height) = (number(&mut body, 4)?, number(&mut body, 4)?);
                pixels = pixels.saturating_add(width.saturating_mul(height));
            }
            // The page, its end and that of a stripe, the end of the file, profiles, comments.
            48..=52 | 62 => {}
            _ => return None,
        }
    }
    Some(pixels)
}

/// The type of the segment at the start of `rest` and the bytes of its data, which its header is
/// taken from (ISO/IEC 14492, 7.2).
fn segment(rest: &mut &[u8]) -> Option<(u64, usize)> {
    let segment = number(rest, 4)?;
    let flags = number(rest, 1)?;
    let referred = match number(rest, 1)? >> 5 {
        count @ 0..=4 => count,
        _ => return None,
    };
    let reference = match segment {
        0..=256 => 1,
        257..=65536 => 2,
        _ => 4,
    };
    for _ in 0..referred {
        number(rest, reference)?;
    }
    number(rest, if flags & 0x40 == 0 { 1 } else { 4 })?;
    let length = number(rest, 4)?;
    // A length not known is written as the largest, which no data have.
    Some((flags & 0x3f, usize::try_from(length).ok()?))
}

/// The number the first `bytes` of `rest` are.
fn number(rest: &mut &[u8], bytes: usize) -> Option<u64> {
    let taken = rest.split_off(..bytes)?;
    Some(
        taken
            .iter()
            .fold(0, |all, byte| (all << 8) | u64::from(*byte)),
    )
}
