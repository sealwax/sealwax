//! What dashing a line costs the renderer. hayro cuts the whole of a path into dashes, on the image
//! or off it, and holds the outlines of all of them at once while it draws them: a line of a few
//! bytes a kilometre long, dashed every few points, holds gigabytes. A negative length it never
//! ends cutting.

use hayro::hayro_interpret::StrokeProps;
use hayro::hayro_interpret::util::x_y_advances;
use hayro::kurbo::{Affine, BezPath, PathEl, Point};

use super::{Meter, Refusal};

/// The shortest period hayro dashes a line with, in pixels: it draws a line of a shorter one whole.
const MIN_PERIOD: f32 = 0.1;
/// Bytes the renderer holds for each dash while it draws them, measured on hayro 0.10, rounded up.
const DASH: f64 = 288.0;
/// What cutting a dash along a curve takes, in things drawn: it is measured along the curve.
const CURVED: f64 = 8.0;

/// The dashes stroking a path cuts it into, along straight segments and along curves.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Dashes {
    pub(super) straight: f64,
    pub(super) curved: f64,
}

impl Meter {
    /// Stroking `path`, in user space, with `line`, the user space mapped to the image by
    /// `transform`.
    pub(super) fn dashed(&mut self, path: &BezPath, transform: Affine, line: &StrokeProps) {
        match dashes(path, transform, line) {
            Some(dashes) => {
                self.hold(DASH * (dashes.straight + dashes.curved));
                self.drawn += dashes.straight + CURVED * dashes.curved;
            }
            None => self.refused = Some(Refusal::Unsupported("negative dash length")),
        }
    }
}

/// The dashes stroking `path` with `line` cuts it into, `transform` mapping it to the image; `None`
/// when a length of the pattern is negative.
pub(super) fn dashes(path: &BezPath, transform: Affine, line: &StrokeProps) -> Option<Dashes> {
    // As the renderer reads the pattern.
    let period: f32 = line.dash_array.iter().map(|n| n.abs()).sum();
    let (x, y) = x_y_advances(&transform);
    #[allow(clippy::cast_possible_truncation)]
    let factor = x.length().max(y.length()) as f32;
    if !matches!((period * factor).partial_cmp(&MIN_PERIOD), Some(order) if order.is_ge()) {
        return Some(Dashes::default());
    }
    if line.dash_array.iter().any(|length| *length < 0.0) {
        return None;
    }
    // Every other length of the pattern draws a dash.
    #[allow(clippy::cast_precision_loss)]
    let per_unit = line.dash_array.len() as f64 / 2.0 / f64::from(period);
    let mut dashes = Dashes::default();
    let (mut start, mut at) = (Point::ZERO, Point::ZERO);
    let along = |dashes: &mut f64, points: &[Point], at: &mut Point| {
        for point in points {
            *dashes += (*point - *at).hypot() * per_unit;
            *at = *point;
        }
    };
    for element in path.elements() {
        match *element {
            // The pattern starts again with each part.
            PathEl::MoveTo(point) => {
                (start, at) = (point, point);
                dashes.straight += 1.0;
            }
            PathEl::LineTo(point) => along(&mut dashes.straight, &[point], &mut at),
            PathEl::QuadTo(control, point) => along(&mut dashes.curved, &[control, point], &mut at),
            PathEl::CurveTo(first, second, point) => {
                along(&mut dashes.curved, &[first, second, point], &mut at);
            }
            PathEl::ClosePath => along(&mut dashes.straight, &[start], &mut at),
        }
    }
    Some(dashes)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use hayro::kurbo::{Circle, Shape as _};

    use super::*;

    fn line(pattern: &[f32]) -> StrokeProps {
        StrokeProps {
            dash_array: pattern.iter().copied().collect(),
            ..StrokeProps::default()
        }
    }

    #[test]
    fn a_path_is_cut_in_a_dash_a_period_and_one_more_for_each_part() {
        let mut path = BezPath::new();
        path.move_to((0.0, 0.0));
        path.line_to((300.0, 400.0));
        path.close_path();
        let cut = dashes(&path, Affine::IDENTITY, &line(&[3.0, 2.0])).unwrap();
        assert_eq!(
            cut,
            Dashes {
                straight: 201.0,
                curved: 0.0
            }
        );
        // A pattern of four lengths draws two dashes a period.
        let cut = dashes(&path, Affine::IDENTITY, &line(&[3.0, 2.0, 1.0, 4.0])).unwrap();
        assert_eq!(cut.straight, 201.0);
    }

    #[test]
    fn curves_count_apart_and_no_shorter_than_they_are() {
        let circle = Circle::new((0.0, 0.0), 100.0).to_path(0.1);
        let cut = dashes(&circle, Affine::IDENTITY, &line(&[1.0, 1.0])).unwrap();
        assert!(cut.curved >= 100.0 * std::f64::consts::PI, "{cut:?}");
        assert!(cut.curved < 115.0 * std::f64::consts::PI, "{cut:?}");
    }

    #[test]
    fn a_period_too_short_on_the_image_draws_the_line_whole() {
        let mut path = BezPath::new();
        path.move_to((0.0, 0.0));
        path.line_to((1e9, 0.0));
        let short = line(&[0.04, 0.05]);
        assert_eq!(
            dashes(&path, Affine::IDENTITY, &short),
            Some(Dashes::default())
        );
        let grown = dashes(&path, Affine::scale(2.0), &short).unwrap();
        assert!(grown.straight > 1e10, "{grown:?}");
        assert_eq!(
            dashes(&path, Affine::IDENTITY, &line(&[])),
            Some(Dashes::default())
        );
        assert_eq!(
            dashes(&path, Affine::IDENTITY, &line(&[f32::NAN, 2.0])),
            Some(Dashes::default())
        );
    }

    #[test]
    fn a_negative_length_is_told() {
        let mut path = BezPath::new();
        path.move_to((0.0, 0.0));
        path.line_to((10.0, 0.0));
        assert_eq!(dashes(&path, Affine::IDENTITY, &line(&[-3.0, 2.0])), None);
        // Unless the line is drawn whole.
        let tiny = line(&[-0.01, 0.01]);
        assert_eq!(
            dashes(&path, Affine::IDENTITY, &tiny),
            Some(Dashes::default())
        );
    }
}
