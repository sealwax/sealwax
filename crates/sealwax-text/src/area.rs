//! What lies under the areas of a redaction. What has no surface is under one it is in: text or an
//! image a matrix flattens is still in the file, and readers extract it.

use hayro_interpret::kurbo::{Affine, Point, Rect, Vec2};

/// What two shapes share along an axis counts past this, for an axis of length one.
const SLACK: f64 = 1e-9;

/// Whether the parallelogram of `points` (origin, along the baseline, up, both) overlaps an area
/// by any surface: no axis of either separates them (the separating axis theorem), a touch along
/// an edge not counting. Where it is cannot be told when a point is not finite: it may be there.
pub(crate) fn covered(points: &[Point; 4], areas: &[Rect]) -> bool {
    if !points.iter().all(|p| p.x.is_finite() && p.y.is_finite()) {
        return !areas.is_empty();
    }
    let along = points[1] - points[0];
    let up = points[2] - points[0];
    let axes = [
        Vec2::new(1.0, 0.0),
        Vec2::new(0.0, 1.0),
        Vec2::new(-along.y, along.x),
        Vec2::new(-up.y, up.x),
    ];
    areas.iter().any(|area| {
        let corners = [
            Point::new(area.x0, area.y0),
            Point::new(area.x1, area.y0),
            Point::new(area.x1, area.y1),
            Point::new(area.x0, area.y1),
        ];
        axes.iter().all(|axis| {
            let length = axis.hypot();
            length == 0.0
                || share(
                    extent(points, *axis),
                    extent(&corners, *axis),
                    SLACK * length,
                )
        })
    })
}

/// The corners of `rect`, as [`covered`] takes them.
pub(crate) fn corners(rect: Rect) -> [Point; 4] {
    [
        (rect.x0, rect.y0),
        (rect.x1, rect.y0),
        (rect.x0, rect.y1),
        (rect.x1, rect.y1),
    ]
    .map(Point::from)
}

/// Whether what is painted within `painted` may be under `area`.
pub(crate) fn meets(painted: Rect, area: Rect) -> bool {
    share((painted.x0, painted.x1), (area.x0, area.x1), SLACK)
        && share((painted.y0, painted.y1), (area.y0, area.y1), SLACK)
}

/// How far a line `width` wide reaches on each side of its path once `matrix` applies, which may
/// stretch it more one way than the other; one of no width is drawn a device pixel wide.
pub(crate) fn line_reach(width: f64, matrix: Affine) -> Vec2 {
    let [a, b, c, d, ..] = matrix.as_coeffs();
    let half = width.abs() / 2.0;
    Vec2::new((half * a.hypot(c)).max(0.5), (half * b.hypot(d)).max(0.5))
}

/// Whether what `matrix` places has a surface, and a place in it can be found back.
pub(crate) fn has_surface(matrix: Affine) -> bool {
    let inverse = matrix.inverse();
    matrix.is_finite() && inverse.is_finite()
}

/// The first and the last of `points` along `axis`.
fn extent(points: &[Point; 4], axis: Vec2) -> (f64, f64) {
    points.iter().fold((f64::MAX, f64::MIN), |(low, high), p| {
        let t = p.to_vec2().dot(axis);
        (low.min(t), high.max(t))
    })
}

/// Whether `shape` and `area` share more than an end, or `shape` is but a point of the area.
fn share(shape: (f64, f64), area: (f64, f64), slack: f64) -> bool {
    let shared = shape.1.min(area.1) - shape.0.max(area.0);
    if shape.1 - shape.0 <= slack && area.1 - area.0 > slack {
        shared >= -slack
    } else {
        shared > slack
    }
}
