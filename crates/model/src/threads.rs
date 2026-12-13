//! Thread sizes: ISO metric (coarse and common fine pitches) and ANSI Unified (UNC and
//! UNF), with the drill sizes holes need.
//!
//! Every length is in millimetres. Tap drills follow the usual rule of thumb (major
//! diameter minus pitch for metric threads, about 75 % thread engagement for Unified),
//! clearance holes the medium (normal) fit.

use crate::feature::ThreadStandard;

/// One thread size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThreadSize {
    /// The family.
    pub standard: ThreadStandard,
    /// Designation, e.g. `"M6x1"` or `"1/4-20 UNC"`.
    pub designation: &'static str,
    /// Nominal (major) diameter.
    pub major: f64,
    /// Pitch (distance between crests).
    pub pitch: f64,
    /// Drill for a tapped hole.
    pub tap_drill: f64,
    /// Drill for a clearance hole (normal fit).
    pub clearance: f64,
}

impl ThreadSize {
    /// Height of the fundamental 60° triangle, `√3/2 · P`.
    pub fn triangle_height(&self) -> f64 {
        self.pitch * 3f64.sqrt() / 2.0
    }

    /// Basic minor diameter of an external thread (ISO 68-1: `D − 1.226869·P`).
    pub fn minor(&self) -> f64 {
        self.major - 1.226_869 * self.pitch
    }
}

const fn m(designation: &'static str, major: f64, pitch: f64, clearance: f64) -> ThreadSize {
    ThreadSize {
        standard: ThreadStandard::IsoMetric,
        designation,
        major,
        pitch,
        tap_drill: major - pitch,
        clearance,
    }
}

const INCH: f64 = 25.4;

const fn u(
    designation: &'static str,
    major_in: f64,
    tpi: f64,
    tap_in: f64,
    clearance_in: f64,
) -> ThreadSize {
    ThreadSize {
        standard: ThreadStandard::Unified,
        designation,
        major: major_in * INCH,
        pitch: INCH / tpi,
        tap_drill: tap_in * INCH,
        clearance: clearance_in * INCH,
    }
}

/// Every size, metric first, each family by size.
pub const SIZES: &[ThreadSize] = &[
    m("M1.6x0.35", 1.6, 0.35, 1.8),
    m("M2x0.4", 2.0, 0.4, 2.4),
    m("M2.5x0.45", 2.5, 0.45, 2.9),
    m("M3x0.5", 3.0, 0.5, 3.4),
    m("M4x0.7", 4.0, 0.7, 4.5),
    m("M5x0.8", 5.0, 0.8, 5.5),
    m("M6x1", 6.0, 1.0, 6.6),
    m("M8x1.25", 8.0, 1.25, 9.0),
    m("M8x1", 8.0, 1.0, 9.0),
    m("M10x1.5", 10.0, 1.5, 11.0),
    m("M10x1.25", 10.0, 1.25, 11.0),
    m("M12x1.75", 12.0, 1.75, 13.5),
    m("M12x1.5", 12.0, 1.5, 13.5),
    m("M12x1.25", 12.0, 1.25, 13.5),
    m("M14x2", 14.0, 2.0, 15.5),
    m("M16x2", 16.0, 2.0, 17.5),
    m("M16x1.5", 16.0, 1.5, 17.5),
    m("M20x2.5", 20.0, 2.5, 22.0),
    m("M20x1.5", 20.0, 1.5, 22.0),
    m("M24x3", 24.0, 3.0, 26.0),
    m("M30x3.5", 30.0, 3.5, 33.0),
    m("M36x4", 36.0, 4.0, 39.0),
    u("#4-40 UNC", 0.112, 40.0, 0.089, 0.120),
    u("#6-32 UNC", 0.138, 32.0, 0.1065, 0.150),
    u("#8-32 UNC", 0.164, 32.0, 0.136, 0.177),
    u("#10-24 UNC", 0.190, 24.0, 0.1495, 0.201),
    u("#10-32 UNF", 0.190, 32.0, 0.159, 0.201),
    u("1/4-20 UNC", 0.250, 20.0, 0.201, 0.266),
    u("1/4-28 UNF", 0.250, 28.0, 0.213, 0.266),
    u("5/16-18 UNC", 0.3125, 18.0, 0.257, 0.332),
    u("5/16-24 UNF", 0.3125, 24.0, 0.272, 0.332),
    u("3/8-16 UNC", 0.375, 16.0, 0.3125, 0.397),
    u("3/8-24 UNF", 0.375, 24.0, 0.332, 0.397),
    u("1/2-13 UNC", 0.500, 13.0, 0.4219, 0.531),
    u("1/2-20 UNF", 0.500, 20.0, 0.4531, 0.531),
];

/// The sizes of one family.
pub fn sizes(standard: ThreadStandard) -> impl Iterator<Item = &'static ThreadSize> {
    SIZES.iter().filter(move |s| s.standard == standard)
}

/// A size by designation (case and spaces ignored).
pub fn find(designation: &str) -> Option<&'static ThreadSize> {
    let norm = |s: &str| {
        s.chars()
            .filter(|c| !c.is_whitespace())
            .flat_map(char::to_lowercase)
            .collect::<String>()
    };
    let want = norm(designation);
    SIZES.iter().find(|s| norm(s.designation) == want)
}

/// The size whose major diameter is nearest `diameter` (mm), preferring coarse pitches.
pub fn nearest(standard: ThreadStandard, diameter: f64) -> Option<&'static ThreadSize> {
    sizes(standard).min_by(|a, b| {
        let da = (a.major - diameter).abs();
        let db = (b.major - diameter).abs();
        da.total_cmp(&db).then(b.pitch.total_cmp(&a.pitch))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_sane() {
        for s in SIZES {
            assert!(s.tap_drill < s.major && s.major < s.clearance, "{s:?}");
            assert!(s.minor() < s.tap_drill + 0.3 * s.pitch, "{s:?}");
        }
        assert_eq!(find("m6 x 1").unwrap().pitch, 1.0);
        assert!((find("1/4-20 UNC").unwrap().major - 6.35).abs() < 1e-9);
        assert_eq!(
            nearest(ThreadStandard::IsoMetric, 8.1).unwrap().designation,
            "M8x1.25"
        );
    }
}
