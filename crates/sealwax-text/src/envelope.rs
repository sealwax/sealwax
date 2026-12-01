//! The corners of what is drawn, and the box that encloses them in the direction of writing.

use hayro_interpret::kurbo::{Point, Vec2};

use crate::Bounds;

pub(crate) type Corners = [Point; 4];

pub(crate) fn xy(p: Point) -> [f64; 2] {
    [p.x, p.y]
}

pub(crate) fn bounds(corners: Corners) -> Bounds {
    let [first, rest @ ..] = corners;
    rest.iter()
        .fold([first.x, first.y, first.x, first.y], |b, p| {
            [b[0].min(p.x), b[1].min(p.y), b[2].max(p.x), b[3].max(p.y)]
        })
}

pub(crate) fn include(b: &mut Bounds, c: Bounds) {
    *b = [
        b[0].min(c[0]),
        b[1].min(c[1]),
        b[2].max(c[2]),
        b[3].max(c[3]),
    ];
}

/// Enclose corners in the first glyph's coordinate system. Its up axis can be slanted
/// or reflected. Taking page-aligned bounds first would lose the rotation and shear.
pub(crate) struct Envelope {
    anchor: Point,
    along: Vec2,
    up: Vec2,
    extents: Bounds,
}

impl Envelope {
    pub(crate) fn new(corners: Corners, along: Vec2) -> Self {
        let mut up = (corners[0] - corners[2]).normalize();
        if !up.x.is_finite() || !up.y.is_finite() || along.cross(up).abs() < 1e-9 {
            up = Vec2::new(-along.y, along.x);
        }
        let mut result = Self {
            anchor: corners[2],
            along,
            up,
            extents: [0.0; 4],
        };
        result.extend(corners);
        result
    }

    pub(crate) fn extend(&mut self, corners: Corners) {
        let det = self.along.cross(self.up);
        let local = corners.map(|point| {
            let v = point - self.anchor;
            Point::new(v.cross(self.up) / det, self.along.cross(v) / det)
        });
        include(&mut self.extents, bounds(local));
    }

    pub(crate) fn corners(&self) -> Corners {
        let [x0, y0, x1, y1] = self.extents;
        let point = |x, y| self.anchor + self.along * x + self.up * y;
        [point(x0, y1), point(x1, y1), point(x0, y0), point(x1, y0)]
    }
}
