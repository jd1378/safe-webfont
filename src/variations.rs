//! How outlines and distances change between light and bold.

use write_fonts::read::collections::IntSet;
use write_fonts::read::types::GlyphId;

use crate::bytes::{Budget, Changes, Table};

/// Four points beside each outline stand for its width and height.
const PHANTOM_POINTS: usize = 4;

/// The table `gvar` without the glyphs that are left out. `points` has the number of points or parts of every glyph.
/// Returns nothing if a change belongs to a point that does not exist, which is how devices were attacked, or if there
/// is a byte that nobody can explain.
pub fn rebuild(old: Table, axes: usize, kept: &IntSet<GlyphId>, points: &[usize]) -> Option<Vec<u8>> {
    const HEADER: usize = 20;
    const LONG_OFFSETS: u16 = 1;
    let shared_count = old.size(6)?;
    if old.u32(0)? != 0x10000 || old.size(4)? != axes || old.size(12)? != points.len() {
        return None;
    }
    let shared = old.from(old.long_size(8)?)?.0.get(..shared_count * axes * 2)?;
    let all = old.from(old.long_size(16)?)?.0;
    let offset = |number: usize| match old.u16(14)? & LONG_OFFSETS {
        0 => Some(2 * old.size(HEADER + 2 * number)?),
        _ => old.long_size(HEADER + 4 * number),
    };

    let mut offsets = vec![0];
    let mut changes: Vec<u8> = Vec::new();
    let mut end = offset(0)?;
    for (number, points) in points.iter().enumerate() {
        // If this went back, many glyphs could share the same bytes, and each gets a copy.
        let start = std::mem::replace(&mut end, offset(number + 1)?);
        let data = all.get(start..end)?;
        if kept.contains(GlyphId::new(u32::try_from(number).ok()?)) && !data.is_empty() {
            check(Table(data), axes, shared_count, points + PHANTOM_POINTS)?;
            changes.extend(data);
        }
        offsets.push(u32::try_from(changes.len()).ok()?);
    }

    let shared_at = HEADER + 4 * offsets.len();
    let mut table = vec![0, 1, 0, 0];
    table.extend(u16::try_from(axes).ok()?.to_be_bytes());
    table.extend(u16::try_from(shared_count).ok()?.to_be_bytes());
    table.extend(u32::try_from(shared_at).ok()?.to_be_bytes());
    table.extend(u16::try_from(points.len()).ok()?.to_be_bytes());
    table.extend(LONG_OFFSETS.to_be_bytes());
    table.extend(u32::try_from(shared_at + shared.len()).ok()?.to_be_bytes());
    table.extend(offsets.iter().flat_map(|offset: &u32| offset.to_be_bytes()));
    table.extend(shared);
    table.extend(changes);
    Some(table)
}

/// Reads the changes of one glyph to the last byte.
fn check(data: Table, axes: usize, shared_count: usize, points: usize) -> Option<()> {
    const SHARED_POINTS: u16 = 0x8000;
    const OWN_PEAK: u16 = 0x8000;
    const HAS_RANGE: u16 = 0x4000;
    const OWN_POINTS: u16 = 0x2000;
    const RESERVED: u16 = 0x1000;
    const NUMBER: u16 = 0xfff;
    let (count, mut body) = (data.u16(0)?, data.size(2)?);
    let mut header = 4;
    let mut parts = Vec::new();
    for _ in 0..count & NUMBER {
        let (size, flags) = (data.size(header)?, data.u16(header + 2)?);
        header += 4;
        if flags & OWN_PEAK != 0 {
            header += 2 * axes;
        } else if usize::from(flags & NUMBER) >= shared_count {
            return None;
        }
        if flags & HAS_RANGE != 0 {
            header += 4 * axes;
        }
        if flags & RESERVED != 0 {
            return None;
        }
        parts.push((size, flags & OWN_POINTS != 0));
    }
    if header != body || count & !(SHARED_POINTS | NUMBER) != 0 {
        return None;
    }
    let mut shared = points;
    if count & SHARED_POINTS != 0 {
        shared = moved_points(data, &mut body, points)?;
    }
    for (size, has_own_points) in parts {
        let end = body + size;
        let part = Table(data.0.get(..end)?);
        let moved = if has_own_points { moved_points(part, &mut body, points)? } else { shared };
        // First all steps to the side, then all steps up.
        skip_steps(part, &mut body, moved)?;
        skip_steps(part, &mut body, moved)?;
        if body != end {
            return None;
        }
    }
    // Filled up to an even length.
    let rest = data.0.get(body..)?;
    (rest.len() < 4 && rest.iter().all(|byte| *byte == 0)).then_some(())
}

/// How many points move. Each has to exist, and to come after the one before.
fn moved_points(data: Table, at: &mut usize, points: usize) -> Option<usize> {
    let next = |at: &mut usize| {
        *at += 1;
        data.u8(*at - 1).map(usize::from)
    };
    let mut count = next(at)?;
    if count == 0 {
        return Some(points);
    }
    if count & 0x80 != 0 {
        count = (count & 0x7f) << 8 | next(at)?;
        // Some readers would take this for all points, and others for none.
        if count == 0 {
            return None;
        }
    }
    let (mut known, mut point) = (0, 0);
    while known < count {
        let control = next(at)?;
        for _ in 0..=control & 0x7f {
            let step = if control & 0x80 != 0 { next(at)? << 8 | next(at)? } else { next(at)? };
            point += step;
            if point >= points || (step == 0 && known > 0) {
                return None;
            }
            known += 1;
        }
    }
    (known == count).then_some(count)
}

fn skip_steps(data: Table, at: &mut usize, count: usize) -> Option<()> {
    let mut known = 0;
    while known < count {
        let control = data.u8(*at)?;
        let run = usize::from(control & 0x3f) + 1;
        let size = match control & 0xc0 {
            0x80 => 0,
            0x40 => 2,
            0 => 1,
            _ => return None,
        };
        known += run;
        *at += 1 + size * run;
    }
    (known == count).then_some(())
}

/// Checks a store of changes for distances. Without `axes`, the font does not change, and nobody reads the store.
pub fn item_store(budget: &mut Budget, table: Table, axes: Option<usize>) -> Option<Changes> {
    const LONG_WORDS: usize = 0x8000;
    let count = table.size(6)?;
    let regions = table.from(table.long_size(2)?)?;
    let region_count = regions.size(2)?;
    if table.u16(0)? != 1 || axes.is_some_and(|axes| regions.size(0) != Some(axes)) {
        return None;
    }
    budget.read(table, 8 + 4 * count)?;
    budget.read(regions, region_count.checked_mul(regions.size(0)?)?.checked_mul(6)?.checked_add(4)?)?;
    budget.spend(8 * region_count)?;
    let mut changes = Vec::new();
    for number in 0..count {
        let offset = table.long_size(8 + 4 * number)?;
        if offset == 0 {
            changes.push(0);
            continue;
        }
        budget.count_group();
        let data = table.from(offset)?;
        let (items, words, columns) = (data.size(0)?, data.size(2)?, data.size(4)?);
        let row = columns + (words & !LONG_WORDS);
        let row = if words & LONG_WORDS != 0 { 2 * row } else { row };
        budget.read(data, 6 + 2 * columns + items.checked_mul(row)?)?;
        let mut known = (0..columns).map(|number| data.size(6 + 2 * number));
        if words & !LONG_WORDS > columns || !known.all(|region| region.is_some_and(|region| region < region_count)) {
            return None;
        }
        changes.push(items);
    }
    Some(Changes(changes))
}

/// The tables `HVAR` and `MVAR`.
pub fn hvar(budget: &mut Budget, table: Table, axes: usize) -> Option<()> {
    budget.start_packing();
    budget.read(table, 20)?;
    let changes = item_store(budget, table.from(table.long_size(4)?)?, Some(axes))?;
    for at in [8, 12, 16] {
        let offset = table.long_size(at)?;
        if offset != 0 {
            index_map(budget, table.from(offset)?, &changes)?;
        }
    }
    // Without a map for the widths, each glyph has the change of its own number.
    if table.u32(8)? == 0 {
        changes.has(0, budget.counts.glyphs.checked_sub(1)?)?;
    }
    if table.u32(0)? == 0x10000 { budget.can_be_packed() } else { None }
}

fn index_map(budget: &mut Budget, table: Table, changes: &Changes) -> Option<()> {
    let (header, count) = match table.u8(0)? {
        0 => (4, table.size(2)?),
        1 => (6, table.long_size(2)?),
        _ => return None,
    };
    // Glyphs behind the end of the map have the change of its last entry, so there has to be one.
    if count == 0 {
        return None;
    }
    let format = table.u8(1)?;
    let (size, bits) = (usize::from(format >> 4 & 3) + 1, (format & 0xf) + 1);
    let end = count.checked_mul(size)?.checked_add(header)?;
    budget.read(table, end)?;
    table.0.get(header..end)?.chunks_exact(size).try_for_each(|entry| {
        let entry = entry.iter().fold(0, |number, byte| number << 8 | u32::from(*byte));
        changes.has((entry >> bits) as usize, (entry & ((1 << bits) - 1)) as usize)
    })
}

pub fn mvar(budget: &mut Budget, table: Table, axes: usize) -> Option<()> {
    const RECORD: usize = 8;
    let (size, count, store) = (table.size(6)?, table.size(8)?, table.size(10)?);
    if table.u32(0)? != 0x10000 || (count > 0 && size != RECORD) {
        return None;
    }
    budget.start_packing();
    budget.read(table, 12 + RECORD * count)?;
    if store == 0 {
        return (count == 0).then_some(());
    }
    let changes = item_store(budget, table.from(store)?, Some(axes))?;
    for record in (0..count).map(|number| 12 + RECORD * number) {
        changes.has(table.size(record + 4)?, table.size(record + 6)?)?;
    }
    budget.can_be_packed()
}
