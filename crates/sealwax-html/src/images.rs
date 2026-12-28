//! Convert straight RGBA to an RGB image and an optional PDF soft mask.

use std::collections::HashMap;
use std::io::Write;

use flate2::{Compression, write::ZlibEncoder};
use kurbo::Affine;
use peniko::{Extend, ImageAlphaType, ImageBrush, ImageFormat};
use sealwax_compose::{Image, ImageColorSpace, ImageFilter};
use sealwax_core::{Error, Limits, Result};
use umbruch::{
    display_list::{DisplayItem, Drawing},
    image::LoadedImage,
};

/// Check declared dimensions before AnyRender decodes the page. Check the actual
/// dimensions again on each brush, including images from SVG and color fonts.
pub(super) fn check(drawing: &Drawing, limits: &Limits) -> Result<()> {
    let mut remaining = limits.max_render_bytes;
    for op in drawing.items() {
        limits.check_time()?;
        if let DisplayItem::Image { image, .. } = op
            && let LoadedImage::Raster(raster) = image.as_ref()
        {
            let bytes = pixels(raster.width, raster.height, limits)? * 4;
            remaining = remaining.checked_sub(bytes).ok_or(Error::LimitExceeded {
                what: "max_render_bytes",
            })?;
        }
    }
    Ok(())
}

fn pixels(width: u32, height: u32, limits: &Limits) -> Result<u64> {
    let count = u64::from(width) * u64::from(height);
    if count > limits.max_image_pixels {
        return Err(Error::LimitExceeded {
            what: "max_image_pixels",
        });
    }
    if count > limits.max_render_bytes / 4 {
        return Err(Error::LimitExceeded {
            what: "max_render_bytes",
        });
    }
    Ok(count)
}

pub(super) struct Images<'a> {
    dest: &'a mut Vec<Image>,
    indices: HashMap<(u64, u32), usize>,
    limits: &'a Limits,
}

impl<'a> Images<'a> {
    pub(super) fn new(dest: &'a mut Vec<Image>, limits: &'a Limits) -> Self {
        Self {
            dest,
            indices: HashMap::new(),
            limits,
        }
    }

    pub(super) fn add(&mut self, brush: ImageBrush, alpha: f32) -> Result<Option<(usize, Affine)>> {
        let data = brush.image;
        let (width, height) = (data.width, data.height);
        let pixels = pixels(width, height, self.limits)?;
        if data.format != ImageFormat::Rgba8
            || data.alpha_type != ImageAlphaType::Alpha
            || data.data.as_ref().len() as u64 != pixels * 4
            || brush.sampler.x_extend != Extend::Pad
            || brush.sampler.y_extend != Extend::Pad
        {
            return Ok(None);
        }
        let opacity = alpha * brush.sampler.alpha;
        let key = (data.data.id(), opacity.to_bits());
        let index = match self.indices.entry(key) {
            std::collections::hash_map::Entry::Occupied(e) => *e.get(),
            std::collections::hash_map::Entry::Vacant(e) => {
                let image = rgba(data.data.as_ref(), width, height, opacity, self.limits)?;
                self.dest.push(image);
                *e.insert(self.dest.len() - 1)
            }
        };
        // A PDF image occupies the unit square with the first row at y=1.
        let h = f64::from(height);
        Ok(Some((
            index,
            Affine::new([f64::from(width), 0., 0., -h, 0., h]),
        )))
    }
}

fn rgba(bytes: &[u8], width: u32, height: u32, opacity: f32, limits: &Limits) -> Result<Image> {
    let mut rgb = Vec::with_capacity(bytes.len() / 4 * 3);
    let mut alpha = Vec::with_capacity(bytes.len() / 4);
    let mut transparent = false;
    for (i, pixel) in bytes.as_chunks::<4>().0.iter().enumerate() {
        if i % 65536 == 0 {
            limits.check_time()?;
        }
        let &[r, g, b, a] = pixel;
        rgb.extend_from_slice(&[r, g, b]);
        let a = (f32::from(a) * opacity).round() as u8;
        transparent |= a != 255;
        alpha.push(a);
    }
    let image = |color_space, data| -> Result<Image> {
        let (data, filter) = compress(data, limits)?;
        Ok(Image {
            width,
            height,
            color_space,
            data,
            bits_per_component: 8,
            filter,
            soft_mask: None,
            interpolate: true,
        })
    };
    let mut result = image(ImageColorSpace::Rgb, rgb)?;
    if transparent {
        result.soft_mask = Some(Box::new(image(ImageColorSpace::Gray, alpha)?));
    }
    Ok(result)
}

fn compress(data: Vec<u8>, limits: &Limits) -> Result<(Vec<u8>, ImageFilter)> {
    let mut stream = ZlibEncoder::new(Vec::new(), Compression::fast());
    for chunk in data.chunks(256 << 10) {
        limits.check_time()?;
        stream.write_all(chunk).map_err(|_| crate::layout_error())?;
    }
    let encoded = stream.finish().map_err(|_| crate::layout_error())?;
    if encoded.len() < data.len() {
        Ok((encoded, ImageFilter::Flate))
    } else {
        Ok((data, ImageFilter::None))
    }
}
