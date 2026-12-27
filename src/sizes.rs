//! How much there is to draw. A glyph can be made of others, so a few bytes could ask for work without end.

use std::collections::BTreeMap;

use write_fonts::read::tables::glyf::{Anchor, Glyf, Glyph, SimpleGlyph};
use write_fonts::read::tables::loca::Loca;
use write_fonts::read::types::GlyphId;
use write_fonts::tables::maxp::Maxp;

/// More than rich calligraphy needs, also for a glyph with all its parts. Handjet draws each dot of a letter as a part,
/// and needs 90 of them with 17280 points.
const MAX_POINTS: usize = 20_000;
const MAX_PARTS: usize = 100;
/// All parts of parts together. Each has to be drawn, also if it is empty.
const MAX_ALL_PARTS: usize = 1000;
/// Parts that have parts themselves. Fonts have one or two levels.
const MAX_DEPTH: usize = 6;

#[derive(Clone, Copy, Default)]
pub struct Size {
    /// With those of all parts, and so are the contours.
    points: usize,
    contours: usize,
    parts: usize,
    all_parts: usize,
    depth: usize,
}

impl Size {
    /// The points that the glyph brings itself.
    pub fn own_points(&self) -> usize {
        if self.parts > 0 { 0 } else { self.points }
    }

    /// What the table of variations can move: the parts of a glyph that is made of others, or else its points.
    pub fn movable(&self) -> usize {
        if self.parts > 0 { self.parts } else { self.points }
    }
}

pub struct Sizes<'a> {
    loca: &'a Loca<'a>,
    glyf: &'a Glyf<'a>,
    known: BTreeMap<GlyphId, Size>,
}

impl<'a> Sizes<'a> {
    pub fn new(loca: &'a Loca<'a>, glyf: &'a Glyf<'a>) -> Self {
        Self { loca, glyf, known: BTreeMap::new() }
    }

    /// Nothing if the glyph is damaged, too large, or contains itself.
    pub fn of(&mut self, glyph: GlyphId) -> Option<Size> {
        self.at_level(glyph, 0)
    }

    fn at_level(&mut self, glyph: GlyphId, level: usize) -> Option<Size> {
        if level > MAX_DEPTH {
            return None;
        }
        if let Some(size) = self.known.get(&glyph) {
            return Some(*size);
        }
        let mut size = Size::default();
        let glyph_data = self.loca.get_glyf(glyph, self.glyf).ok()?;
        // Browsers refuse the whole font if a box ends before it starts.
        if glyph_data.as_ref().is_some_and(|data| data.x_min() > data.x_max() || data.y_min() > data.y_max()) {
            return None;
        }
        match glyph_data {
            None => {}
            Some(Glyph::Simple(outline)) => {
                size.points = count_points(&outline)?;
                size.contours = outline.end_pts_of_contours().len();
            }
            Some(Glyph::Composite(whole)) => {
                for component in whole.components() {
                    let part = self.at_level(component.glyph, level + 1)?;
                    // Hangs a point of this part on one of those before.
                    if let Anchor::Point { base, component: own } = component.anchor
                        && (usize::from(base) >= size.points || usize::from(own) >= part.points)
                    {
                        return None;
                    }
                    size.points += part.points;
                    size.contours += part.contours;
                    size.parts += 1;
                    size.all_parts += part.all_parts + 1;
                    size.depth = size.depth.max(part.depth + 1);
                    if size.points > MAX_POINTS
                        || size.parts > MAX_PARTS
                        || size.all_parts > MAX_ALL_PARTS
                        || size.depth > MAX_DEPTH
                    {
                        return None;
                    }
                }
            }
        }
        self.known.insert(glyph, size);
        Some(size)
    }

    /// Readers may set aside as much memory as the font announces, so it has to announce what we have seen.
    pub fn announce(&self, maxp: &mut Maxp) {
        let largest = |is_composed: bool, number: fn(&Size) -> usize| {
            let sizes = self.known.values().filter(|size| (size.parts > 0) == is_composed);
            u16::try_from(sizes.map(number).max().unwrap_or(0)).unwrap_or(u16::MAX)
        };
        for (field, number) in [
            (&mut maxp.max_points, largest(false, |size| size.points)),
            (&mut maxp.max_contours, largest(false, |size| size.contours)),
            (&mut maxp.max_composite_points, largest(true, |size| size.points)),
            (&mut maxp.max_composite_contours, largest(true, |size| size.contours)),
            (&mut maxp.max_component_elements, largest(true, |size| size.parts)),
            (&mut maxp.max_component_depth, largest(true, |size| size.depth)),
        ] {
            *field = Some(number);
        }
    }
}

/// Nothing if the contours do not follow each other, a step between two points does not fit into the file, or a point
/// belongs to a cubic curve. Only few readers know those here, and browsers refuse them.
fn count_points(outline: &SimpleGlyph) -> Option<usize> {
    let mut ends = outline.end_pts_of_contours().iter().map(|end| usize::from(end.get()) + 1);
    let count = ends.try_fold(0, |last, end| (end > last).then_some(end))?;
    if count > MAX_POINTS {
        return None;
    }
    let (mut x, mut y, mut known) = (0i16, 0i16, 0);
    for point in outline.points().take(count) {
        point.x.checked_sub(x).and(point.y.checked_sub(y))?;
        if point.cubic {
            return None;
        }
        (x, y, known) = (point.x, point.y, known + 1);
    }
    (known == count).then_some(count)
}
