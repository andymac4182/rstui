//! Small, offline projections for caller-supplied geographic coordinates.
use super::{PlotScale, PlotVector};

/// Geographic coordinates are always (longitude, latitude) in degrees.
/// Map coordinates use degrees on X and a matching scale on Y. These
/// spherical projections are for display, not measurement or navigation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapProjection {
    origin: f64,
    mercator: bool,
}

fn wrap(lon: f64) -> f64 {
    let x = lon.rem_euclid(360.);
    if x >= 180. { x - 360. } else { x }
}

impl MapProjection {
    /// Plate carrée, centered on Greenwich. Straight, equally spaced
    /// meridians and parallels.
    #[must_use]
    pub const fn plate_carree() -> Self {
        Self {
            origin: 0.,
            mercator: false,
        }
    }
    /// Spherical Web Mercator. Latitude is clamped at the edge of the
    /// square world (approximately ±85.05113 degrees).
    #[must_use]
    pub const fn web_mercator() -> Self {
        Self {
            origin: 0.,
            mercator: true,
        }
    }
    /// Place this meridian at X = 0. For a Pacific view use 180 degrees.
    /// Ignore a nonfinite longitude.
    #[must_use]
    pub fn centered(mut self, lon: f64) -> Self {
        if lon.is_finite() {
            self.origin = wrap(lon);
        }
        self
    }
    /// Horizontal and vertical domains for a full-world plot. For
    /// accurate aspect ratios, allow twice as many columns as rows per
    /// square degree in these coordinates.
    #[must_use]
    pub fn scales(self) -> [PlotScale; 2] {
        let h = if self.mercator { 180. } else { 90. };
        [PlotScale::linear(-180., 180.), PlotScale::linear(-h, h)]
    }
    /// Project degrees into plot coordinates. Invalid latitudes and
    /// nonfinite coordinates break a path.
    #[must_use]
    pub fn project(self, lon: f64, lat: f64) -> Option<(f64, f64)> {
        if !lon.is_finite() || !(-90.0..=90.).contains(&lat) {
            return None;
        }
        let x = wrap(wrap(lon) - self.origin);
        let y = if self.mercator {
            lat.to_radians()
                .tan()
                .asinh()
                .to_degrees()
                .clamp(-180., 180.)
        } else {
            lat
        };
        Some((x, y))
    }
    /// Resolve a projected hit back to (longitude, latitude). Longitudes
    /// are wrapped to the half-open range from -180 to 180.
    #[must_use]
    pub fn inverse(self, x: f64, y: f64) -> Option<(f64, f64)> {
        let h = if self.mercator { 180. } else { 90. };
        if !(-180.0..=180.).contains(&x) || !(-h..=h).contains(&y) {
            return None;
        }
        let lat = if self.mercator {
            y.to_radians().sinh().atan().to_degrees()
        } else {
            y
        };
        Some((wrap(x + self.origin), lat))
    }
    /// Append a projected polyline to a reusable segment buffer. Use
    /// [`super::PlotMark::Segments`] to paint the result. Consecutive
    /// points take the shorter longitude interval. Edges crossing the
    /// map seam split at its two sides with a common projected Y.
    /// Insert intermediate points for long or curved routes.
    pub fn append(self, points: impl IntoIterator<Item = (f64, f64)>, out: &mut Vec<PlotVector>) {
        let mut last: Option<(f64, f64)> = None;
        for (lon, lat) in points {
            let next = self.project(lon, lat);
            if let (Some(p), Some(q)) = (last, next) {
                let d = q.0 - p.0;
                if d.abs() > 180. {
                    let edge = if d > 0. { -180. } else { 180. };
                    let before = (edge - p.0).abs();
                    let t = before / (before + (-edge - q.0).abs());
                    let y = p.1 + (q.1 - p.1) * t;
                    if p.0 != edge {
                        out.push(PlotVector::new(p, (edge, y)));
                    }
                    if q.0 != -edge {
                        out.push(PlotVector::new((-edge, y), q));
                    }
                } else {
                    out.push(PlotVector::new(p, q));
                }
            }
            last = next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn round_trip_world_when_panning_and_clamp_the_poles() {
        for m in [MapProjection::plate_carree(), MapProjection::web_mercator()] {
            for center in [-260., 0., 136., 180.] {
                let view = m.centered(center);
                for lon in -180..180 {
                    for lat in (-85..=85).step_by(10) {
                        let (x, y) = view.project(lon.into(), lat.into()).unwrap();
                        let (a, b) = view.inverse(x, y).unwrap();
                        assert!((a - f64::from(lon)).abs() < 1e-8);
                        assert!((b - f64::from(lat)).abs() < 1e-8);
                    }
                }
            }
        }
        let m = MapProjection::web_mercator();
        assert_eq!(m.project(0., 90.), Some((0., 180.)));
        assert_eq!(m.project(0., -90.), Some((0., -180.)));
        assert_eq!(m.project(0., -91.), None);
        assert_eq!(m.project(f64::NAN, 0.), None);
        assert_eq!(m.inverse(180., 180.1), None);
        let (_, y) = m.project(0., 45.).unwrap();
        assert!((y - 50.498_986_710_526_21).abs() < 1e-10);
    }

    #[test]
    fn split_seams_on_both_sides_and_break_at_invalid_points() {
        let m = MapProjection::plate_carree();
        for side in [1., -1.] {
            let mut out = Vec::new();
            let path = [
                (side * 174., 2.),
                (-side * 178., 10.),
                (0., f64::NAN),
                (20., 1.),
            ];
            m.append(path, &mut out);
            assert_eq!(out.len(), 2);
            assert_eq!(out[0].end, (side * 180., 8.));
            assert_eq!(out[1].start, (-side * 180., 8.));
            out.clear();
            m.centered(180.).append(path, &mut out);
            assert_eq!(out.len(), 1);
            assert_eq!(out[0].start, (-6. * side, 2.));
            assert_eq!(out[0].end, (2. * side, 10.));
        }
    }
}
