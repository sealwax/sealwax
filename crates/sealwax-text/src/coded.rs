//! What an image's own data say of it: a JPEG 2000 or JBIG2 image is decoded to the size they
//! give it, and a fax to the one its parameters do, whatever its dictionary declares.

use hayro_interpret::hayro_syntax::Filter;
use hayro_interpret::hayro_syntax::object::Stream;
use sealwax_core::{Error, Limits, Result};

/// What opens a JPEG 2000 codestream: its first two markers.
const CODESTREAM: &[u8] = &[0xff, 0x4f, 0xff, 0x51];
/// Where a codestream says how many components it has.
const COMPONENTS: usize = 40;

/// An image as its data describe it.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodedImage {
    pub width: u32,
    pub height: u32,
    /// Its colours, and its alpha when it has one.
    pub components: u16,
    /// How many times it can be decoded halved.
    pub halvings: u32,
}

impl CodedImage {
    /// What the data of `image` say of it: `None` for a format decoded to the size its
    /// dictionary declares, or data the decoder cannot read either.
    ///
    /// # Errors
    /// [`Error::LimitExceeded`] for an image of more pixels than
    /// [`Limits::max_image_pixels`], or as [`Limits::image_data`].
    pub fn read(image: &Stream<'_>, limits: &Limits) -> Result<Option<Self>> {
        let coded = match image.filters().last() {
            Some(Filter::JpxDecode) => jpeg2000(&limits.image_data(image)?),
            Some(Filter::Jbig2Decode) => jbig2(&limits.image_data(image)?),
            Some(Filter::CcittFaxDecode) => limits.fax(image)?.map(|(width, height)| Self {
                width,
                height,
                components: 1,
                halvings: 0,
            }),
            _ => None,
        };
        match coded {
            Some(coded) if coded.pixels() > limits.max_image_pixels => Err(Error::LimitExceeded {
                what: "max_image_pixels",
            }),
            coded => Ok(coded),
        }
    }

    /// Check that `image` and its masks are decoded to no more pixels than
    /// [`Limits::max_image_pixels`].
    ///
    /// # Errors
    /// As [`CodedImage::read`].
    pub(crate) fn check(image: &Stream<'_>, limits: &Limits) -> Result<()> {
        Self::read(image, limits)?;
        for key in [&b"SMask"[..], b"Mask"] {
            if let Some(mask) = image.dict().get::<Stream<'_>>(key) {
                Self::read(&mask, limits)?;
            }
        }
        Ok(())
    }

    fn pixels(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }
}

fn jpeg2000(data: &[u8]) -> Option<CodedImage> {
    let size = |target| {
        let settings = hayro_jpeg2000::DecodeSettings {
            resolve_palette_indices: false,
            strict: false,
            target_resolution: target,
            ..hayro_jpeg2000::DecodeSettings::default()
        };
        // As hayro-syntax opens it: a bare codestream first, whose components are then not
        // counted, and one of more than 255 is decoded too. Its size is the same for any number
        // of colours.
        let image = hayro_jpeg2000::Image::from_codestream(data, 1, &settings)
            .or_else(|_| hayro_jpeg2000::Image::new(data, &settings))
            .ok()?;
        Some((image.width(), image.height()))
    };
    let (width, height) = size(None)?;
    let (_, smallest) = size(Some((1, 1)))?;
    // The decoder does not tell the components it decodes. Boxes may come before the codestream:
    // of all that looks like one, the most.
    let components = data
        .windows(CODESTREAM.len())
        .enumerate()
        .filter(|(_, window)| *window == CODESTREAM)
        .filter_map(|(at, _)| data.get(at + COMPONENTS..)?.first_chunk())
        .map(|count| u16::from_be_bytes(*count))
        .max()?;
    // Halved sizes are rounded up.
    let halved = (f64::from(height) / f64::from(smallest.max(1))).log2();
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let halvings = halved.round().max(0.0) as u32;
    Some(CodedImage {
        width,
        height,
        components,
        halvings,
    })
}

fn jbig2(data: &[u8]) -> Option<CodedImage> {
    let settings = hayro_jbig2::DecodeSettings::default();
    let page = hayro_jbig2::Page::new_embedded(data, None, &settings).ok()?;
    Some(CodedImage {
        width: page.width(),
        height: page.height(),
        components: 1,
        halvings: 0,
    })
}
