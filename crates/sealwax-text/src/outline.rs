//! What a path covers once painted: its points, half its line around them, and what its corners and
//! its ends add to that.

use hayro_interpret::StrokeProps;
use hayro_interpret::hayro_syntax::object::Dict;
use hayro_interpret::kurbo::{
    Affine, BezPath, Cap, CubicBez, Join, ParamCurve as _, PathEl, Point, Rect, Vec2,
};

use crate::area::{covered, line_reach, meets};

/// How lines are drawn.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Pen {
    width: f64,
    /// Whether the ends of a line go half its width further, square.
    squared: bool,
    /// Whether the sides of two lines that meet go on until they do, and how many times the width
    /// of the lines the point they make may be long.
    mitred: bool,
    miter_limit: f64,
}

impl Default for Pen {
    fn default() -> Self {
        Self {
            width: 1.0,
            squared: false,
            mitred: true,
            miter_limit: 10.0,
        }
    }
}

impl Pen {
    /// The one hayro draws with.
    pub(crate) fn of(line: &StrokeProps) -> Self {
        Self {
            width: f64::from(line.line_width),
            squared: line.line_cap == Cap::Square,
            mitred: line.line_join == Join::Miter,
            miter_limit: f64::from(line.miter_limit),
        }
    }

    /// How far each side of a line goes from its middle once `matrix` applies.
    pub(crate) fn reach(&self, matrix: Affine) -> Vec2 {
        line_reach(self.width, matrix)
    }

    /// Operator `w`, `J`, `j` or `M`.
    pub(crate) fn set(&mut self, operator: &[u8], value: Option<f64>) {
        match (operator, value) {
            (b"w", Some(width)) => self.width = width,
            (b"J", Some(cap)) => self.squared = cap.trunc() == 2.0,
            (b"j", Some(join)) => self.mitred = ![1.0, 2.0].contains(&join.trunc()),
            (b"M", Some(limit)) => self.miter_limit = limit,
            _ => {}
        }
    }

    /// The operators that set it, for a content drawn with it, as hayro draws a Type 3 glyph with
    /// the pen of the content around: what each draws differs in nothing else.
    pub(crate) fn operators(&self) -> String {
        let number = |value: f64| {
            let value = if value.is_finite() { value } else { 0.0 };
            format!("{:.6}", value.clamp(-1e9, 1e9))
        };
        format!(
            "{} w {} J {} j {} M\n",
            number(self.width),
            if self.squared { 2 } else { 0 },
            if self.mitred { 0 } else { 1 },
            number(self.miter_limit),
        )
    }

    /// Operator `gs`, for graphics state `state`.
    pub(crate) fn set_from(&mut self, state: &Dict<'_>) {
        let entries: [(&[u8], &[u8]); 4] =
            [(b"LW", b"w"), (b"LC", b"J"), (b"LJ", b"j"), (b"ML", b"M")];
        for (key, operator) in entries {
            self.set(operator, state.get::<f32>(key).map(f64::from));
        }
    }

    /// Where the sides of two lines that meet do, when they go that far.
    fn tip(&self, corner: &Corner) -> Option<Point> {
        let length = (2.0 / (1.0 + corner.from.dot(corner.to))).sqrt();
        let ahead = corner.from - corner.to;
        if !self.mitred || length > self.miter_limit || ahead.hypot() < 1e-6 {
            return None;
        }
        Some(corner.at + ahead.normalize() * (self.width.abs() / 2.0 * length))
    }

    /// The two points of the square end of a line.
    fn square(&self, end: &End) -> [Point; 2] {
        let ahead = end.to * (self.width.abs() / 2.0);
        let aside = Vec2::new(-ahead.y, ahead.x);
        [end.at + ahead + aside, end.at + ahead - aside]
    }
}

/// Where two lines meet, with the directions of the first and of the second.
struct Corner {
    at: Point,
    from: Vec2,
    to: Vec2,
}

/// Where a line ends, with the direction it would go on in.
struct End {
    at: Point,
    to: Vec2,
}

/// How many times a curve is cut in two to tell where it goes.
const CUTS: u32 = 6;

/// A side of what a path fills.
enum Edge {
    Line(Point, Point),
    Curve(CubicBez),
    /// Of a malformed operator.
    Unknown,
}

impl Edge {
    fn enters(&self, area: Rect, matrix: Affine) -> bool {
        match *self {
            Self::Line(start, end) => {
                let (start, end) = (matrix * start, matrix * end);
                covered(&[start, start, end, end], &[area])
            }
            Self::Curve(curve) => curve_enters(matrix * curve, area, CUTS),
            Self::Unknown => true,
        }
    }
}

/// Whether the box of the points of `curve`, which it is in, meets `area`; cut `cuts` times, so that
/// the boxes of its parts are close to it.
fn curve_enters(curve: CubicBez, area: Rect, cuts: u32) -> bool {
    let hull = Rect::from_points(curve.p0, curve.p1)
        .union_pt(curve.p2)
        .union_pt(curve.p3);
    if hull.is_finite() && !meets(hull, area) {
        return false;
    }
    let (first, second) = curve.subdivide();
    cuts == 0 || curve_enters(first, area, cuts - 1) || curve_enters(second, area, cuts - 1)
}

/// A path being built.
#[derive(Default)]
pub(crate) struct Outline {
    /// The box of its points, each where the matrix set then places it, as the format says.
    bounds: Option<Rect>,
    /// The same before any matrix: hayro places them all with the one set when the path is painted.
    unplaced: Option<Rect>,
    /// The matrix of its first operator.
    matrix: Option<Affine>,
    corners: Vec<Corner>,
    ends: Vec<End>,
    start: Point,
    current: Point,
    /// What bounds it once filled, before any matrix, when that is asked for.
    edges: Option<Vec<Edge>>,
    /// The directions the subpath being built starts and arrives in, once it goes somewhere.
    directions: Option<(Vec2, Vec2)>,
}

impl Outline {
    /// That of `path`, before any matrix.
    pub(crate) fn of(path: &BezPath) -> Self {
        let mut outline = Self::default();
        for element in path.elements() {
            let (operator, points): (&[u8], Vec<Point>) = match *element {
                PathEl::MoveTo(a) => (b"m", vec![a]),
                PathEl::LineTo(a) => (b"l", vec![a]),
                PathEl::QuadTo(a, b) => (b"v", vec![a, b]),
                PathEl::CurveTo(a, b, c) => (b"c", vec![a, b, c]),
                PathEl::ClosePath => (b"h", Vec::new()),
            };
            let numbers: Vec<f64> = points.iter().flat_map(|point| [point.x, point.y]).collect();
            outline.add(operator, &numbers, Affine::IDENTITY);
        }
        outline.bounds = None;
        outline
    }

    /// One that tells whether its edges enter an area.
    pub(crate) fn with_edges() -> Self {
        Self {
            edges: Some(Vec::new()),
            ..Self::default()
        }
    }

    /// Whether filling the path while `matrix` is set leaves `area` of one colour: none of its edges
    /// enters it.
    pub(crate) fn is_even_over(&self, area: Rect, matrix: Affine) -> bool {
        let Some(edges) = &self.edges else {
            return false;
        };
        // Filled, it is closed.
        let last = Edge::Line(self.current, self.start);
        let last = (self.current != self.start).then_some(&last);
        let mut edges = edges.iter().chain(last);
        self.matrix == Some(matrix) && edges.all(|edge| !edge.enters(area, matrix))
    }

    /// The corners that `pen` draws a point around, each with where that ends.
    pub(crate) fn tips(&self, pen: &Pen) -> impl Iterator<Item = (Point, Point)> {
        let tip = |corner: &Corner| Some((corner.at, pen.tip(corner)?));
        self.corners.iter().filter_map(tip)
    }

    /// Operator `m`, `l`, `c`, `v`, `y`, `re` or `h`, while `matrix` is set.
    pub(crate) fn add(&mut self, operator: &[u8], numbers: &[f64], matrix: Affine) {
        self.matrix.get_or_insert(matrix);
        let pairs = numbers.as_chunks::<2>().0.iter();
        let mut points: Vec<Point> = pairs.map(|[x, y]| Point::new(*x, *y)).collect();
        if operator == b"re" {
            let &[x, y, width, height, ..] = numbers else {
                return;
            };
            let (right, top) = (x + width, y + height);
            points = [(x, y), (right, y), (right, top), (x, top)]
                .map(Point::from)
                .to_vec();
        }
        for point in &points {
            extend(&mut self.bounds, matrix * *point);
            extend(&mut self.unplaced, *point);
        }
        match (operator, points.as_slice()) {
            (b"h", _) => self.close(),
            (b"re", _) => self.rectangle(&points),
            (b"m", [.., point]) => self.start_at(*point),
            // The first point of the curve is where the path is, or its second where it ends.
            (b"v", &[second, end]) => self.go_through(&[self.current, second, end]),
            (b"y", &[first, end]) => self.go_through(&[first, end, end]),
            _ => self.go_through(&points),
        }
    }

    fn rectangle(&mut self, corners: &[Point]) {
        if let [first, others @ ..] = corners {
            self.start_at(*first);
            for corner in others {
                self.go_through(&[*corner]);
            }
            self.close();
        }
    }

    fn start_at(&mut self, point: Point) {
        if self.current != self.start {
            self.add_edge(&[self.start]);
        }
        self.leave_open();
        self.start = point;
        self.current = point;
    }

    /// A line or a curve by `points`: it leaves towards the first that is elsewhere, and arrives
    /// from the last that is.
    fn go_through(&mut self, points: &[Point]) {
        let Some(&end) = points.last() else {
            return;
        };
        self.add_edge(points);
        let at = self.current;
        let leaves = points.iter().find_map(|point| direction(at, *point));
        let before = points.iter().rev().skip(1).chain([&at]);
        let arrives = before.into_iter().find_map(|point| direction(*point, end));
        self.current = end;
        let (Some(leaves), Some(arrives)) = (leaves, arrives.or(leaves)) else {
            return;
        };
        let first = match self.directions {
            Some((first, from)) => {
                let to = leaves;
                self.corners.push(Corner { at, from, to });
                first
            }
            None => leaves,
        };
        self.directions = Some((first, arrives));
    }

    /// The edge from where the path is by `points`.
    fn add_edge(&mut self, points: &[Point]) {
        let Some(edges) = &mut self.edges else {
            return;
        };
        edges.push(match *points {
            [end] => Edge::Line(self.current, end),
            [first, second, end] => Edge::Curve(CubicBez::new(self.current, first, second, end)),
            _ => Edge::Unknown,
        });
    }

    /// Operator `h`, and what `s`, `b` and `b*` do first.
    pub(crate) fn close(&mut self) {
        if self.current != self.start {
            self.go_through(&[self.start]);
        }
        if let Some((to, from)) = self.directions.take() {
            let at = self.start;
            self.corners.push(Corner { at, from, to });
        }
    }

    fn leave_open(&mut self) {
        if let Some((first, last)) = self.directions.take() {
            let (start, current) = (self.start, self.current);
            self.ends.push(End {
                at: start,
                to: -first,
            });
            self.ends.push(End {
                at: current,
                to: last,
            });
        }
    }

    /// The box of what painting the path while `matrix` is set covers, with `pen` when it is
    /// stroked; two when that matrix is not the one it was built with, for those who place it with
    /// the one and with the other. None without a point.
    pub(crate) fn painted(mut self, pen: Option<&Pen>, matrix: Affine) -> Vec<Rect> {
        self.leave_open();
        let moved = self
            .unplaced
            .filter(|_| self.matrix != Some(matrix) || self.bounds.is_none());
        let moved = moved.map(|unplaced| matrix.transform_rect_bbox(unplaced));
        let placed = self.bounds.into_iter().chain(moved);
        placed
            .filter(Rect::is_finite)
            .map(|bounds| pen.map_or(bounds, |pen| self.stroked(bounds, pen, matrix)))
            .collect()
    }

    /// `bounds` with what stroking the path adds.
    fn stroked(&self, bounds: Rect, pen: &Pen, matrix: Affine) -> Rect {
        let reach = pen.reach(matrix);
        let mut painted = Some(bounds.inflate(reach.x, reach.y));
        for (_, tip) in self.tips(pen) {
            extend(&mut painted, matrix * tip);
        }
        for end in self.ends.iter().filter(|_| pen.squared) {
            for point in pen.square(end) {
                extend(&mut painted, matrix * point);
            }
        }
        painted.unwrap_or(bounds)
    }
}

fn extend(bounds: &mut Option<Rect>, point: Point) {
    if point.is_finite() {
        let point = Rect::from_points(point, point);
        *bounds = Some(bounds.map_or(point, |bounds| bounds.union(point)));
    }
}

/// The direction from one point to another, if that is elsewhere.
fn direction(from: Point, to: Point) -> Option<Vec2> {
    let way = to - from;
    let length = way.hypot();
    (length > 0.0 && length.is_finite()).then(|| way / length)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    fn painted(path: &[(&str, &[f64])], pen: &Pen, matrix: Affine) -> Rect {
        let mut outline = Outline::default();
        for (operator, numbers) in path {
            outline.add(operator.as_bytes(), numbers, matrix);
        }
        let painted = outline.painted(Some(pen), matrix);
        assert_eq!(painted.len(), 1);
        painted[0]
    }

    fn assert_near(found: Rect, expected: [f64; 4], case: &str) {
        let found = [found.x0, found.y0, found.x1, found.y1];
        let near = found
            .iter()
            .zip(expected)
            .all(|(a, b)| (a - b).abs() < 0.01);
        assert!(near, "{case}: {found:?}");
    }

    fn pen(settings: &[(&str, f64)]) -> Pen {
        let mut pen = Pen::default();
        for (operator, value) in settings {
            pen.set(operator.as_bytes(), Some(*value));
        }
        pen
    }

    /// Two lines 2 wide that go up and come back down meet at 10 x half their width past their end,
    /// or at none.
    #[test]
    fn a_corner_reaches_where_its_sides_meet() {
        // Half the angle has a sine of 0.2: five times half the width.
        let side = 0.2 / 0.96_f64.sqrt() * 100.0;
        let path: [(&str, &[f64]); 3] = [
            ("m", &[-side, 0.0]),
            ("l", &[0.0, 100.0]),
            ("l", &[side, 0.0]),
        ];
        let low = -1.0;
        for (settings, top) in [
            (&[("w", 2.0)][..], 105.0),
            (&[("w", 2.0), ("M", 5.1)], 105.0),
            (&[("w", 2.0), ("M", 4.9)], 101.0),
            (&[("w", 2.0), ("j", 1.0)], 101.0),
            (&[("w", 2.0), ("j", 2.0)], 101.0),
            (&[("w", 2.0), ("j", 2.0), ("j", 0.0)], 105.0),
        ] {
            let found = painted(&path, &pen(settings), Affine::IDENTITY);
            let expected = [-side - 1.0, low, side + 1.0, top];
            assert_near(found, expected, &format!("{settings:?}"));
        }
        // Closed, its two other corners do too, less far.
        let mut closed = path.to_vec();
        closed.push(("h", &[]));
        let found = painted(&closed, &pen(&[("w", 2.0)]), Affine::IDENTITY);
        assert!(found.x1 > side + 1.2 && found.x0 < -side - 1.2, "{found:?}");
        // As curves that leave and arrive the same way.
        let curves: [(&str, &[f64]); 3] = [
            ("m", &[-side, 0.0]),
            ("v", &[-side / 2.0, 50.0, 0.0, 100.0]),
            ("y", &[side / 2.0, 50.0, side, 0.0]),
        ];
        let found = painted(&curves, &pen(&[("w", 2.0)]), Affine::IDENTITY);
        assert_near(found, [-side - 1.0, low, side + 1.0, 105.0], "curves");
    }

    #[test]
    fn straight_lines_and_boxes_reach_half_their_width() {
        let wide = pen(&[("w", 2.0), ("J", 2.0)]);
        let line: [(&str, &[f64]); 3] =
            [("m", &[0.0, 5.0]), ("l", &[5.0, 5.0]), ("l", &[9.0, 5.0])];
        let found = painted(&line, &wide, Affine::IDENTITY);
        assert_near(found, [-1.0, 4.0, 10.0, 6.0], "line");
        let found = painted(&[("re", &[0.0, 0.0, 9.0, 5.0])], &wide, Affine::IDENTITY);
        assert_near(found, [-1.0, -1.0, 10.0, 6.0], "box");
    }

    /// Turned by an eighth, the corner of a box or of a square end goes further than half the line.
    #[test]
    fn what_is_turned_reaches_further() {
        let turned = Affine::rotate(std::f64::consts::FRAC_PI_4);
        let (diagonal, reach) = (10.0 * 2.0_f64.sqrt(), 2.0_f64.sqrt());
        let found = painted(
            &[("re", &[0.0, 0.0, 10.0, 10.0])],
            &pen(&[("w", 2.0)]),
            turned,
        );
        let half = diagonal / 2.0 + reach;
        assert_near(found, [-half, -reach, half, diagonal + reach], "box");
        let line: [(&str, &[f64]); 2] = [("m", &[0.0, 0.0]), ("l", &[10.0, 0.0])];
        for (cap, reach) in [(0.0, 1.0), (1.0, 1.0), (2.0, reach)] {
            let found = painted(&line, &pen(&[("w", 2.0), ("J", cap)]), turned);
            let end = diagonal / 2.0 + reach;
            assert_near(found, [-reach, -reach, end, end], "line");
        }
    }

    /// hayro places a path with the matrix set when it is painted, others with those set when it is
    /// built.
    #[test]
    fn a_matrix_set_in_a_path_counts_both_ways() {
        let mut outline = Outline::default();
        outline.add(b"re", &[0.0, 0.0, 5.0, 5.0], Affine::IDENTITY);
        let found = outline.painted(None, Affine::translate((20.0, 0.0)));
        assert_eq!(found.len(), 2);
        assert_near(found[0], [0.0, 0.0, 5.0, 5.0], "as built");
        assert_near(found[1], [20.0, 0.0, 25.0, 5.0], "as painted");
    }
}
