//! Convert AnyRender paths and brushes into PDF drawing operations.

use anyrender::{
    Paint,
    recording::{FillCommand, StrokeCommand},
};
use kurbo::{Affine, BezPath, PathEl, Point, QuadBez};
use peniko::{Extend, Fill, Gradient, GradientKind};
use sealwax_compose::{self as sw, Item, Segment};
use sealwax_core::Result;

use crate::{Report, images::Images};

fn path(shape: &BezPath) -> sw::Path {
    let mut segments = Vec::with_capacity(shape.elements().len());
    let mut current = Point::ORIGIN;
    let mut start = current;
    for &element in shape.elements() {
        let (segment, end) = match element {
            PathEl::MoveTo(p) => {
                start = p;
                (Segment::MoveTo(p.x, p.y), p)
            }
            PathEl::LineTo(p) => (Segment::LineTo(p.x, p.y), p),
            PathEl::QuadTo(a, p) => {
                let c = QuadBez::new(current, a, p).raise();
                (
                    Segment::CubicTo(c.p1.x, c.p1.y, c.p2.x, c.p2.y, p.x, p.y),
                    p,
                )
            }
            PathEl::CurveTo(a, b, p) => (Segment::CubicTo(a.x, a.y, b.x, b.y, p.x, p.y), p),
            PathEl::ClosePath => (Segment::Close, start),
        };
        segments.push(segment);
        current = end;
    }
    sw::Path(segments)
}

fn rule(fill: Fill) -> sw::FillRule {
    match fill {
        Fill::EvenOdd => sw::FillRule::EvenOdd,
        Fill::NonZero => sw::FillRule::NonZero,
    }
}

pub(super) fn clip(transform: Affine, shape: BezPath, fill: Fill) -> Item {
    // Only the clip is in this coordinate space. Children have their own transforms.
    Item::Clip {
        path: path(&(transform * shape)),
        fill_rule: rule(fill),
    }
}

pub(super) fn solid(brush: &Paint, alpha: f32) -> Option<sw::Paint> {
    let Paint::Solid(color) = brush else {
        return None;
    };
    let [r, g, b, a] = color.components.map(f64::from);
    Some(sw::Paint {
        color: sw::Color::Rgb(r, g, b),
        alpha: a * f64::from(alpha),
    })
}

pub(super) fn stroke(cmd: StrokeCommand, alpha: f32, report: &mut Report) -> Option<Item> {
    let Some(paint) = solid(&cmd.brush, alpha) else {
        report.count("non-solid stroke");
        return None;
    };
    let s = cmd.style;
    let stroke = sw::Stroke {
        width: s.width,
        cap: match s.start_cap {
            kurbo::Cap::Butt => sw::LineCap::Butt,
            kurbo::Cap::Round => sw::LineCap::Round,
            kurbo::Cap::Square => sw::LineCap::Square,
        },
        join: match s.join {
            kurbo::Join::Miter => sw::LineJoin::Miter,
            kurbo::Join::Round => sw::LineJoin::Round,
            kurbo::Join::Bevel => sw::LineJoin::Bevel,
        },
        miter_limit: s.miter_limit,
        dash: s.dash_pattern.to_vec(),
        dash_phase: s.dash_offset,
    };
    Some(Item::Group(vec![
        Item::Transform(cmd.transform.as_coeffs()),
        Item::Stroke {
            path: path(&cmd.shape),
            stroke,
            paint,
        },
    ]))
}

pub(super) fn fill(
    cmd: FillCommand,
    alpha: f32,
    images: &mut Images<'_>,
    report: &mut Report,
) -> Result<Option<Item>> {
    let path = path(&cmd.shape);
    let fill_rule = rule(cmd.fill);
    let transform = cmd.brush_transform.unwrap_or(Affine::IDENTITY);
    let mut group = vec![Item::Transform(cmd.transform.as_coeffs())];
    if let Some(paint) = solid(&cmd.brush, alpha) {
        group.push(Item::Fill {
            path,
            fill_rule,
            paint,
        });
    } else if let Paint::Image(brush) = cmd.brush {
        let Some((index, placement)) = images.add(brush, alpha)? else {
            report.count("unsupported image");
            return Ok(None);
        };
        group.push(Item::Clip { path, fill_rule });
        group.push(Item::Transform((transform * placement).as_coeffs()));
        group.push(Item::Image(index));
    } else if let Paint::Gradient(brush) = cmd.brush {
        let Some(gradient) = gradient(brush, cmd.transform * transform, alpha) else {
            report.count("unsupported gradient");
            return Ok(None);
        };
        group.push(Item::FillGradient {
            path,
            fill_rule,
            gradient,
        });
    } else {
        report.count("unsupported fill");
        return Ok(None);
    }
    Ok(Some(Item::Group(group)))
}

fn gradient(brush: Gradient, matrix: Affine, alpha: f32) -> Option<sw::LinearGradient> {
    let GradientKind::Linear(line) = brush.kind else {
        return None;
    };
    if brush.extend != Extend::Pad || alpha != 1. {
        return None;
    }
    let mut stops = Vec::new();
    for stop in brush.stops.iter() {
        let [r, g, b, a] = stop
            .color
            .to_alpha_color::<peniko::color::Srgb>()
            .components
            .map(f64::from);
        if a != 1. {
            return None;
        }
        stops.push(sw::GradientStop {
            offset: f64::from(stop.offset),
            color: [r, g, b],
        });
    }
    Some(sw::LinearGradient {
        matrix: matrix.as_coeffs(),
        start: [line.start.x, line.start.y],
        end: [line.end.x, line.end.y],
        stops,
        extend: [true, true],
        linear_light: false,
    })
}
