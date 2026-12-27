//! How outlines change between light and bold.

use write_fonts::read::TopLevelTable;
use write_fonts::read::collections::IntSet;
use write_fonts::read::tables::gvar::Gvar;
use write_fonts::read::types::GlyphId;

/// Four points beside each outline stand for its width and height.
const PHANTOM_POINTS: usize = 4;

/// The table without the glyphs that are left out. `points` has the number of points or parts of every glyph. Returns
/// nothing if a change belongs to a point that does not exist, which is how devices were attacked.
pub fn rebuild(gvar: &Gvar, kept: &IntSet<GlyphId>, points: &[usize]) -> Option<Vec<u8>> {
    let mut offsets = vec![0];
    let mut changes: Vec<u8> = Vec::new();
    for (glyph, points) in (0..).map(GlyphId::new).zip(points) {
        if kept.contains(glyph) {
            check(gvar, glyph, points + PHANTOM_POINTS)?;
            changes.extend(gvar.data_for_gid(glyph).ok()?.iter().flat_map(|data| data.as_bytes()));
        }
        offsets.push(u32::try_from(changes.len()).ok()?);
    }

    let shared = gvar.shared_tuples().ok()?;
    let shared: Vec<u8> = shared.tuples().iter().try_fold(Vec::new(), |mut all, tuple| {
        all.extend(tuple.ok()?.values().iter().flat_map(|value| value.get().to_bits().to_be_bytes()));
        Some(all)
    })?;
    const HEADER: usize = 20;
    let shared_at = HEADER + 4 * offsets.len();
    let changes_at = shared_at + shared.len();

    let mut table = vec![0, 1, 0, 0];
    table.extend(gvar.axis_count().to_be_bytes());
    table.extend(gvar.shared_tuple_count().to_be_bytes());
    table.extend(u32::try_from(shared_at).ok()?.to_be_bytes());
    table.extend(u16::try_from(points.len()).ok()?.to_be_bytes());
    // The offsets have 32 bits.
    table.extend(1u16.to_be_bytes());
    table.extend(u32::try_from(changes_at).ok()?.to_be_bytes());
    table.extend(offsets.iter().flat_map(|offset: &u32| offset.to_be_bytes()));
    table.extend(shared);
    table.extend(changes);
    Some(table)
}

/// The tag of the table that [`rebuild`] makes.
pub const TAG: write_fonts::read::types::Tag = Gvar::TAG;

fn check(gvar: &Gvar, glyph: GlyphId, points: usize) -> Option<()> {
    let Some(changes) = gvar.glyph_variation_data(glyph).ok()? else { return Some(()) };
    let mut all = changes.tuples().flat_map(|tuple| tuple.deltas().take(points + 1));
    all.all(|change| usize::from(change.position) < points).then_some(())
}
