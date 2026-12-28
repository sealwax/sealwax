//! Paint one page at a time in PDF user space. Fonts are shared across pages.

use anyrender::{Scene, recording::RenderCommand};
use kurbo::Affine;
use sealwax_compose::{Composition, Item, Page};
use sealwax_core::{Error, Limits, Result};
use umbruch::display_list::PrintPages;

use crate::{PT, Report, graphics, images::Images, layout_error, points, text::Fonts};

pub(super) fn paint(
    source: &mut PrintPages,
    dest: &mut Composition,
    report: &mut Report,
    limits: &Limits,
) -> Result<()> {
    let usage = umbruch::font_usage::collect(&source.pages, &mut source.font_map);
    let mut fonts = Fonts::new(usage);
    for page in &source.pages {
        limits.check_time()?;
        crate::images::check(&page.display_list, limits)?;
        let mut scene = Scene::new();
        let height = points(page.height);
        let transform = Affine::new([PT, 0., 0., -PT, 0., height]);
        umbruch::paint::paint_page(page, &mut scene, &source.font_map, transform)
            .map_err(|_| layout_error())?;
        let items = translate(scene, dest, &mut fonts, report, limits)?;
        dest.pages.push(Page {
            width: points(page.width),
            height,
            items,
            ..Default::default()
        });
    }
    Ok(())
}

struct Layer {
    items: Vec<Item>,
    alpha: f32,
}

fn translate(
    scene: Scene,
    dest: &mut Composition,
    fonts: &mut Fonts,
    report: &mut Report,
    limits: &Limits,
) -> Result<Vec<Item>> {
    if scene.commands.len() as u64 > limits.max_operators {
        return Err(Error::LimitExceeded {
            what: "max_operators",
        });
    }
    let mut images = Images::new(&mut dest.images, limits);
    let mut layer = Layer {
        items: Vec::new(),
        alpha: 1.,
    };
    let mut stack = Vec::new();
    let mut remaining = limits.max_page_cost;
    for cmd in scene.commands {
        limits.check_time()?;
        charge(&mut remaining, &cmd, limits)?;
        let alpha = layer.alpha;
        let child = match cmd {
            RenderCommand::PushLayer(c) => {
                if c.blend != peniko::BlendMode::default()
                    || c.filter.is_some()
                    || c.backdrop_filter.is_some()
                {
                    report.count("blend or filter");
                }
                Layer {
                    items: vec![graphics::clip(c.transform, c.clip, c.fill)],
                    alpha: alpha * c.alpha,
                }
            }
            RenderCommand::PushClipLayer(c) => Layer {
                items: vec![graphics::clip(c.transform, c.clip, c.fill)],
                alpha,
            },
            RenderCommand::PushMaskLayer(_) => {
                // Never draw a mask as visible page content.
                report.count("mask");
                Layer {
                    items: Vec::new(),
                    alpha: 0.,
                }
            }
            RenderCommand::PopLayer => {
                let mut parent: Layer = stack.pop().ok_or_else(layout_error)?;
                if alpha > 0. {
                    parent.items.push(Item::Group(layer.items));
                }
                layer = parent;
                continue;
            }
            _ if alpha == 0. => continue,
            RenderCommand::GlyphRun(run) => {
                fonts.draw(run, &mut dest.fonts, &mut layer.items, alpha, report)?;
                continue;
            }
            RenderCommand::Fill(c) => {
                layer
                    .items
                    .extend(graphics::fill(c, alpha, &mut images, report)?);
                continue;
            }
            RenderCommand::Stroke(c) => {
                layer.items.extend(graphics::stroke(c, alpha, report));
                continue;
            }
            RenderCommand::BoxShadow(_) => {
                report.count("box shadow");
                continue;
            }
        };
        // Leave space for each drawing's own transform under the composer's depth limit.
        if stack.len() >= 63 {
            return Err(Error::LimitExceeded {
                what: "HTML layer depth",
            });
        }
        stack.push(layer);
        layer = child;
    }
    if !stack.is_empty() {
        return Err(layout_error());
    }
    Ok(layer.items)
}

fn charge(remaining: &mut u64, cmd: &RenderCommand, limits: &Limits) -> Result<()> {
    let cost = match cmd {
        RenderCommand::GlyphRun(run) => {
            // Each embedded glyph is encoded as a two-byte CID.
            if run.glyphs.len() as u64 > limits.max_shown_bytes / 2 {
                return Err(Error::LimitExceeded {
                    what: "max_shown_bytes",
                });
            }
            run.glyphs.len()
        }
        RenderCommand::Fill(c) => c.shape.elements().len(),
        RenderCommand::Stroke(c) => c.shape.elements().len(),
        RenderCommand::PushLayer(c) => c.clip.elements().len(),
        RenderCommand::PushClipLayer(c) => c.clip.elements().len(),
        _ => 0,
    };
    *remaining = remaining
        .checked_sub(1 + cost as u64)
        .ok_or(Error::LimitExceeded {
            what: "max_page_cost",
        })?;
    Ok(())
}
