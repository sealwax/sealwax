//! What an image's own data say of it: a JPEG 2000 or JBIG2 image is decoded to the size they
//! give it, and a fax to the one its parameters do, whatever its dictionary declares.

use hayro_interpret::hayro_syntax::Filter;
use hayro_interpret::hayro_syntax::object::{Name, Object, Stream};
use sealwax_core::{Error, Limits, Result};

use crate::jbig2;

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
    /// The pixels decoding it works on, for each of its components.
    pub work: u64,
}

impl CodedImage {
    /// What the data of `image` say of it: `None` for a format decoded to the size its
    /// dictionary declares, or data the decoder cannot read either.
    ///
    /// # Errors
    /// [`Error::LimitExceeded`] for an image of more pixels than
    /// [`Limits::max_image_pixels`], or one hayro cannot decode without a panic; as
    /// [`Limits::image_data`].
    pub fn read(image: &Stream<'_>, limits: &Limits) -> Result<Option<Self>> {
        let coded = match image.filters().last() {
            Some(Filter::JpxDecode) => {
                let data = limits.image_data(image)?;
                if has_too_many_channels(&data) {
                    return Err(Error::LimitExceeded {
                        what: "image components",
                    });
                }
                jpeg2000(&data)
            }
            Some(Filter::Jbig2Decode) => jbig2::read(image, &limits.image_data(image)?, limits)?
                .map(|(width, height, work)| Self {
                    work,
                    ..Self::of_one_component(width, height)
                }),
            Some(Filter::CcittFaxDecode) => limits
                .fax(image)?
                .map(|(width, height)| Self::of_one_component(width, height)),
            _ => None,
        };
        match coded {
            Some(coded) if coded.pixels() > limits.max_image_pixels => Err(Error::LimitExceeded {
                what: "max_image_pixels",
            }),
            coded => Ok(coded),
        }
    }

    /// Check that `image`, and each of its masks, are decoded to no more pixels than
    /// [`Limits::max_image_pixels`] and take no more than [`Limits::max_render_bytes`] to decode.
    ///
    /// # Errors
    /// [`Error::LimitExceeded`] naming `max_render_bytes`; as [`CodedImage::read`].
    pub(crate) fn check(image: &Stream<'_>, limits: &Limits) -> Result<()> {
        Self::check_one(image, limits)?;
        for key in [&b"SMask"[..], b"Mask"] {
            if let Some(mask) = image.dict().get::<Stream<'_>>(key) {
                Self::check_one(&mask, limits)?;
            }
        }
        Ok(())
    }

    fn check_one(image: &Stream<'_>, limits: &Limits) -> Result<()> {
        let coded = Self::read(image, limits)?;
        let dict = image.dict();
        let side = |short: &[u8], long: &[u8]| {
            let side = dict.get::<u32>(short).or_else(|| dict.get(long));
            f64::from(side.unwrap_or(0))
        };
        let pixels = match coded {
            Some(coded) => f64::from(coded.width) * f64::from(coded.height),
            None => side(b"W", b"Width") * side(b"H", b"Height"),
        };
        #[allow(clippy::cast_precision_loss)]
        if pixels * decoded_pixel(image, coded) > limits.max_render_bytes as f64 {
            return Err(Error::LimitExceeded {
                what: "max_render_bytes",
            });
        }
        Ok(())
    }

    fn of_one_component(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            components: 1,
            halvings: 0,
            work: u64::from(width) * u64::from(height),
        }
    }

    fn pixels(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }
}

/// Whether hayro-syntax 0.10 panics on the JPEG 2000 image in `data`: it counts the channels in a
/// byte, and one of opacity after 255 of colour makes none.
fn has_too_many_channels(data: &[u8]) -> bool {
    [false, true].into_iter().any(|resolve_palette_indices| {
        let settings = hayro_jpeg2000::DecodeSettings {
            resolve_palette_indices,
            strict: false,
            ..hayro_jpeg2000::DecodeSettings::default()
        };
        let bare = hayro_jpeg2000::Image::from_codestream(data, u8::MAX, &settings);
        let image = bare.or_else(|_| hayro_jpeg2000::Image::new(data, &settings));
        image.is_ok_and(|image| image.has_alpha() && image.color_space().num_channels() == u8::MAX)
    })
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
        work: u64::from(width) * u64::from(height),
    })
}

/// What decoding `image` takes for each pixel, until what asked for it has its own copy. hayro reads the
/// short name of an entry first, in the content or not.
#[doc(hidden)]
#[must_use]
pub fn decoded_pixel(image: &Stream<'_>, coded: Option<CodedImage>) -> f64 {
    let dict = image.dict();
    let stencil = is_stencil(image);
    let (components, gray) = if stencil {
        (1.0, true)
    } else {
        components(image)
    };
    let bits = dict
        .get::<u8>(b"BPC")
        .or_else(|| dict.get::<u8>(b"BitsPerComponent"))
        .unwrap_or(if stencil { 1 } else { 8 });
    let colours = if gray { 1.0 } else { 3.0 };
    match image.filters().last() {
        // Several buffers of 4 bytes for each component.
        Some(Filter::JpxDecode) => {
            let components = coded.map_or(components, |coded| f64::from(coded.components));
            4.0 * (2.0 * components + 4.0)
        }
        Some(Filter::DctDecode) => components + colours,
        // The samples, in a buffer that grew to hold them.
        _ => 2.25 * components * f64::from(bits) / 8.0 + colours,
    }
}

/// The nanoseconds decoding `image` to `pixels` takes at the least, `bytes` being those of its data:
/// measured on hayro 0.10 with flat colours and with noise, and rounded down.
#[doc(hidden)]
#[must_use]
pub fn decoding_time(
    image: &Stream<'_>,
    coded: Option<CodedImage>,
    pixels: f64,
    bytes: f64,
) -> f64 {
    let colours = match components(image) {
        _ if is_stencil(image) => 1.0,
        // What the resources name is not known here.
        (4.0, _) if has_named_space(image) => 3.0,
        (components, _) => components,
    };
    let filters = image.filters();
    #[allow(clippy::cast_precision_loss)]
    let (pixels, pixel, byte) = match (filters.last(), coded) {
        (Some(Filter::JpxDecode), Some(coded)) => (pixels, 5.0 * f64::from(coded.components), 30.0),
        (Some(Filter::Jbig2Decode), Some(coded)) => (coded.work as f64, 1.0, 50.0),
        (Some(Filter::CcittFaxDecode), _) => (pixels, 0.1, 5.0),
        (Some(Filter::DctDecode), _) => (pixels, 0.3 * colours, 5.0),
        // Samples in gray are copied; the others are converted.
        _ if colours <= 1.0 => (pixels, 0.15, 2.0),
        _ if colours <= 3.0 => (pixels, 1.5, 2.0),
        _ => (pixels, 5.0, 2.0),
    };
    pixels * pixel + bytes * byte
}

fn is_stencil(image: &Stream<'_>) -> bool {
    let dict = image.dict();
    dict.get::<bool>(b"IM")
        .or_else(|| dict.get::<bool>(b"ImageMask"))
        .unwrap_or(false)
}

fn has_named_space(image: &Stream<'_>) -> bool {
    let dict = image.dict();
    dict.get::<Name<'_>>(b"CS")
        .or_else(|| dict.get::<Name<'_>>(b"ColorSpace"))
        .is_some_and(|name| !matches!(&*name, b"DeviceCMYK" | b"CMYK"))
}

/// The components of an image's colour space, 4 when it does not say, and whether it is gray.
fn components(image: &Stream<'_>) -> (f64, bool) {
    let dict = image.dict();
    let named = |name: &[u8]| match name {
        b"DeviceGray" | b"G" | b"CalGray" => (1.0, true),
        b"Indexed" | b"I" | b"Separation" => (1.0, false),
        b"DeviceRGB" | b"RGB" | b"CalRGB" | b"Lab" => (3.0, false),
        _ => (4.0, false),
    };
    let space = dict
        .get::<Object<'_>>(b"CS")
        .or_else(|| dict.get::<Object<'_>>(b"ColorSpace"));
    match space {
        Some(Object::Name(name)) => named(&name),
        Some(Object::Array(space)) => {
            let mut parts = space.iter::<Object<'_>>();
            let Some(Object::Name(family)) = parts.next() else {
                return (4.0, false);
            };
            match (family.as_ref(), parts.next()) {
                (b"ICCBased", Some(Object::Stream(profile))) => {
                    let components = profile.dict().get::<u8>(b"N").unwrap_or(4);
                    (f64::from(components), components == 1)
                }
                (b"DeviceN", Some(Object::Array(colorants))) => {
                    let components = u32::try_from(colorants.raw_iter().count());
                    (f64::from(components.unwrap_or(u32::MAX)), false)
                }
                (family, _) => named(family),
            }
        }
        _ => (4.0, false),
    }
}
