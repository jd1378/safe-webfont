//! Checks the rules for joining, marks, and kerning before anything is copied.
//!
//! The libraries below follow every offset, however often it leads to the same place and however deep. So everything is
//! read here once, with a limit. Nothing in this file calls itself. Every function returns nothing if the table breaks
//! the rules or is too large.
//!
//! The libraries know newer versions of these tables, with more offsets than are read here. So every version and format
//! that is not named here is refused.

use crate::bytes::{Budget, Table};
use crate::variations;

type Check = fn(&mut Budget, Table) -> Option<()>;

/// Visits every table that a list of offsets of 16 bits leads to. Zero means that there is none.
fn each(budget: &mut Budget, table: Table, at: usize, count: usize, check: Check) -> Option<()> {
    (0..count).try_for_each(|number| one(budget, table, at + 2 * number, check))
}

fn one(budget: &mut Budget, table: Table, at: usize, check: Check) -> Option<()> {
    match table.size(at)? {
        0 => Some(()),
        offset => check(budget, table.from(offset)?),
    }
}

pub fn gsub(budget: &mut Budget, table: Table, axes: Option<usize>) -> Option<()> {
    header(budget, table, axes, 7, substitution)
}

pub fn gpos(budget: &mut Budget, table: Table, axes: Option<usize>) -> Option<()> {
    header(budget, table, axes, 9, position)
}

/// `GSUB` and `GPOS` name the sets of marks and the changes, so this one is checked first.
pub fn gdef(budget: &mut Budget, table: Table, axes: Option<usize>) -> Option<()> {
    let minor = table.u16(2)?;
    if table.u16(0)? != 1 || !matches!(minor, 0 | 2 | 3) {
        return None;
    }
    budget.start_packing();
    budget.read(table, 12)?;
    // The other tables name changes in this store.
    if minor >= 3 && table.u32(14)? != 0 {
        budget.counts.changes = variations::item_store(budget, table.from(table.long_size(14)?)?, axes)?;
    }
    one(budget, table, 4, classes)?;
    one(budget, table, 6, |budget, list| glyph_list(budget, list, words))?;
    one(budget, table, 8, |budget, list| glyph_list(budget, list, |budget, list| offsets(budget, list, caret)))?;
    one(budget, table, 10, classes)?;
    if minor >= 2 {
        one(budget, table, 12, mark_sets)?;
    }
    budget.can_be_packed()
}

type Rules = fn(&mut Budget, Table, u16) -> Option<()>;

fn header(budget: &mut Budget, table: Table, axes: Option<usize>, extension: u16, rules: Rules) -> Option<()> {
    let has_variations = match table.u32(0)? {
        0x10000 => false,
        0x10001 => true,
        _ => return None,
    };
    budget.start_packing();
    budget.read(table, if has_variations { 14 } else { 10 })?;
    let length = |at| match table.size(at)? {
        0 => Some(0),
        offset => table.from(offset)?.size(0),
    };
    (budget.counts.features, budget.counts.lookups) = (length(6)?, length(8)?);
    one(budget, table, 4, |budget, list| tagged(budget, list, script))?;
    one(budget, table, 6, |budget, list| tagged(budget, list, feature))?;
    if table.size(8)? != 0 {
        let list = table.from(table.size(8)?)?;
        let count = list.size(0)?;
        budget.read(list, 2 + 2 * count)?;
        for number in 0..count {
            match list.size(2 + 2 * number)? {
                0 => {}
                offset => lookup(budget, list.from(offset)?, extension, rules)?,
            }
        }
    }
    if has_variations && table.u32(10)? != 0 {
        feature_variations(budget, table.from(table.long_size(10)?)?, axes)?;
    }
    budget.can_be_packed()
}

/// A list of names of four letters, each with a table.
fn tagged(budget: &mut Budget, list: Table, check: Check) -> Option<()> {
    let count = list.size(0)?;
    budget.read(list, 2 + 6 * count)?;
    (0..count).try_for_each(|number| one(budget, list, 2 + 6 * number + 4, check))
}

fn script(budget: &mut Budget, table: Table) -> Option<()> {
    let count = table.size(2)?;
    budget.read(table, 4 + 6 * count)?;
    one(budget, table, 0, language)?;
    (0..count).try_for_each(|number| one(budget, table, 4 + 6 * number + 4, language))
}

fn language(budget: &mut Budget, table: Table) -> Option<()> {
    const NONE: u16 = 0xffff;
    let count = table.size(4)?;
    budget.read(table, 6 + 2 * count)?;
    if table.u16(2)? != NONE {
        table.all_below(2, 1, budget.counts.features)?;
    }
    table.all_below(6, count, budget.counts.features)
}

fn feature(budget: &mut Budget, table: Table) -> Option<()> {
    let count = table.size(2)?;
    budget.read(table, 4 + 2 * count)?;
    table.all_below(4, count, budget.counts.lookups)?;
    // Old tools wrote wrong offsets for these parameters, so they can lead anywhere. Only one kind has a list.
    let parameters = table.size(0)?;
    let list = if parameters == 0 { None } else { table.from(parameters) };
    budget.spend(list.and_then(|list| list.size(12)).map_or(0, |count| 14 + 3 * count))
}

/// For letters that change their form when the font gets bolder.
fn feature_variations(budget: &mut Budget, table: Table, axes: Option<usize>) -> Option<()> {
    if table.u32(0)? != 0x10000 {
        return None;
    }
    let count = table.long_size(4)?;
    budget.read(table, count.checked_mul(8)?.checked_add(8)?)?;
    for record in (0..count).map(|number| 8 + 8 * number) {
        if table.u32(record)? != 0 {
            let conditions = table.from(table.long_size(record)?)?;
            let count = conditions.size(0)?;
            budget.read(conditions, 2 + 4 * count)?;
            budget.count_group();
            for number in 0..count {
                budget.count_group();
                let condition = conditions.from(conditions.long_size(2 + 4 * number)?)?;
                // The other formats contain each other without end, and no browser needs them.
                if condition.u16(0)? != 1 {
                    return None;
                }
                budget.read(condition, 8)?;
                if let Some(axes) = axes {
                    condition.all_below(2, 1, axes)?;
                }
            }
        }
        if table.u32(record + 4)? != 0 {
            let features = table.from(table.long_size(record + 4)?)?;
            let count = features.size(4)?;
            budget.read(features, 6 + 6 * count)?;
            budget.count_group();
            for number in 0..count {
                budget.count_group();
                features.all_below(6 + 6 * number, 1, budget.counts.features)?;
                feature(budget, features.from(features.long_size(6 + 6 * number + 2)?)?)?;
            }
        }
    }
    Some(())
}

fn lookup(budget: &mut Budget, table: Table, extension: u16, rules: Rules) -> Option<()> {
    const HAS_MARK_SET: u16 = 0x10;
    let (kind, flags, count) = (table.u16(0)?, table.u16(2)?, table.size(4)?);
    budget.read(table, 6 + 2 * count)?;
    if flags & HAS_MARK_SET != 0 {
        table.all_below(6 + 2 * count, 1, budget.counts.mark_sets)?;
    }
    let mut inner = None;
    for number in 0..count {
        let offset = table.size(6 + 2 * number)?;
        if offset == 0 {
            continue;
        }
        let subtable = table.from(offset)?;
        budget.count_group();
        if kind != extension {
            rules(budget, subtable, kind)?;
            continue;
        }
        budget.read(subtable, 8)?;
        let real = subtable.u16(2)?;
        if subtable.u16(0)? != 1 || real == extension || *inner.get_or_insert(real) != real {
            return None;
        }
        rules(budget, subtable.from(subtable.long_size(4)?)?, real)?;
    }
    Some(())
}

/// One glyph becomes another.
fn substitution(budget: &mut Budget, table: Table, kind: u16) -> Option<()> {
    match (kind, table.u16(0)?) {
        (1, 1) => {
            budget.read(table, 6)?;
            let (offset, step) = (table.size(2)?, table.size(4)?);
            if offset == 0 {
                return Some(());
            }
            let glyphs = budget.counts.glyphs;
            // After 65535 comes 0, and steps back are written as large steps.
            let step_to = |glyph| (glyph + step) & 0xffff;
            let fits = |start, end| step_to(start) <= step_to(end) && step_to(end) < glyphs;
            count_covered(budget, table.from(offset)?, fits).map(|_| ())
        }
        (1, 2) => {
            let count = table.size(4)?;
            budget.read(table, 6 + 2 * count)?;
            table.all_below(6, count, budget.counts.glyphs)?;
            covers(budget, table, 2, count)
        }
        (2 | 3, 1) => at_base(budget, table, glyphs),
        (4, 1) => at_base(budget, table, |budget, set| offsets(budget, set, ligature)),
        (5, format) => context(budget, table, format),
        (6, format) => chain(budget, table, format),
        (8, 1) => {
            let before = table.size(4)?;
            let after = table.size(6 + 2 * before)?;
            let new = table.size(8 + 2 * (before + after))?;
            budget.read(table, 10 + 2 * (before + after + new))?;
            table.all_below(10 + 2 * (before + after), new, budget.counts.glyphs)?;
            covers(budget, table, 2, new)?;
            each(budget, table, 6, before, coverage)?;
            each(budget, table, 8 + 2 * before, after, coverage)
        }
        _ => None,
    }
}

/// The glyphs of the coverage at 2 have one table each, from 6 on.
fn at_base(budget: &mut Budget, table: Table, check: Check) -> Option<()> {
    let count = table.size(4)?;
    budget.read(table, 6 + 2 * count)?;
    covers(budget, table, 2, count)?;
    each(budget, table, 6, count, check)
}

fn ligature(budget: &mut Budget, table: Table) -> Option<()> {
    let others = table.size(2)?.checked_sub(1)?;
    budget.read(table, 4 + 2 * others)?;
    table.all_below(0, 1, budget.counts.glyphs)?;
    table.all_below(4, others, budget.counts.glyphs)
}

fn position(budget: &mut Budget, table: Table, kind: u16) -> Option<()> {
    let format = table.u16(0)?;
    match (kind, format) {
        (1, 1) => {
            let values = Values::new(table.u16(4)?)?;
            budget.read(table, 6 + values.size)?;
            one(budget, table, 2, coverage)?;
            values.check(budget, table, 6)
        }
        (1, 2) => {
            let (values, count) = (Values::new(table.u16(4)?)?, table.size(6)?);
            budget.read(table, 8 + values.size * count)?;
            budget.spend(TABLE_OF_VALUES * count)?;
            // Noto Sans JP has rules without any entry. They change nothing.
            if count == 0 {
                one(budget, table, 2, coverage)?
            } else {
                covers(budget, table, 2, count)?
            }
            (0..count).try_for_each(|number| values.check(budget, table, 8 + values.size * number))
        }
        (2, 1) => pairs_of_glyphs(budget, table),
        (2, 2) => pairs_of_kinds(budget, table),
        (3, 1) => {
            let count = table.size(4)?;
            budget.read(table, 6 + 4 * count)?;
            covers(budget, table, 2, count)?;
            each(budget, table, 6, 2 * count, anchor)
        }
        (4..=6, 1) => {
            let (kinds, marks) = (table.size(6)?, table.from(table.size(8)?)?);
            let others = table.from(table.size(10)?)?;
            budget.read(table, 12)?;
            let count = marks.size(0)?;
            budget.read(marks, 2 + 4 * count)?;
            covers(budget, table, 2, count)?;
            for mark in (0..count).map(|number| 2 + 4 * number) {
                if marks.size(mark)? >= kinds {
                    return None;
                }
                one(budget, marks, mark + 2, anchor)?;
            }
            let count = others.size(0)?;
            covers(budget, table, 4, count)?;
            if kind != 5 {
                return anchors(budget, others, kinds);
            }
            budget.read(others, 2 + 2 * count)?;
            for number in 0..count {
                match others.size(2 + 2 * number)? {
                    0 => {}
                    offset => anchors(budget, others.from(offset)?, kinds)?,
                }
            }
            Some(())
        }
        (7, format) => context(budget, table, format),
        (8, format) => chain(budget, table, format),
        _ => None,
    }
}

/// Rows with a place for every kind of mark.
fn anchors(budget: &mut Budget, table: Table, kinds: usize) -> Option<()> {
    let count = table.size(0)?.checked_mul(kinds)?;
    // Rows without places need no bytes in the file.
    budget.spend(TABLE_OF_VALUES * table.size(0)?)?;
    budget.read(table, count.checked_mul(2)?.checked_add(2)?)?;
    each(budget, table, 2, count, anchor)
}

fn anchor(budget: &mut Budget, table: Table) -> Option<()> {
    match table.u16(0)? {
        1 => budget.read(table, 6),
        2 => budget.read(table, 8),
        3 => {
            budget.read(table, 10)?;
            each(budget, table, 6, 2, device)
        }
        _ => None,
    }
}

/// The memory for values, also if they are all left out.
const TABLE_OF_VALUES: usize = 8;

/// How far a glyph moves. The format says which numbers are there.
#[derive(Clone, Copy)]
struct Values {
    size: usize,
    /// The first of those that depend on the size of the text or the weight, and how many there are.
    devices: (usize, usize),
}

impl Values {
    fn new(format: u16) -> Option<Self> {
        let count = |bits: u16| (format & bits).count_ones() as usize;
        (format <= 0xff).then(|| Self { size: 2 * count(0xff), devices: (2 * count(0xf), count(0xf0)) })
    }

    fn check(self, budget: &mut Budget, base: Table, at: usize) -> Option<()> {
        each(budget, base, at + self.devices.0, self.devices.1, device)
    }
}

fn pairs_of_glyphs(budget: &mut Budget, table: Table) -> Option<()> {
    let (first, second, count) = (Values::new(table.u16(4)?)?, Values::new(table.u16(6)?)?, table.size(8)?);
    budget.read(table, 10 + 2 * count)?;
    covers(budget, table, 2, count)?;
    for number in 0..count {
        let offset = table.size(10 + 2 * number)?;
        if offset == 0 {
            return None;
        }
        let set = table.from(offset)?;
        let (count, size) = (set.size(0)?, 2 + first.size + second.size);
        budget.read(set, 2 + size * count)?;
        budget.spend(TABLE_OF_VALUES * count)?;
        for pair in (0..count).map(|number| 2 + size * number) {
            set.all_below(pair, 1, budget.counts.glyphs)?;
            first.check(budget, set, pair + 2)?;
            second.check(budget, set, pair + 2 + first.size)?;
        }
    }
    Some(())
}

fn pairs_of_kinds(budget: &mut Budget, table: Table) -> Option<()> {
    let (first, second) = (Values::new(table.u16(4)?)?, Values::new(table.u16(6)?)?);
    let count = table.size(12)?.checked_mul(table.size(14)?)?;
    let size = first.size + second.size;
    budget.spend(count.checked_mul(TABLE_OF_VALUES)?)?;
    budget.read(table, count.checked_mul(size)?.checked_add(16)?)?;
    one(budget, table, 2, coverage)?;
    each(budget, table, 8, 2, classes)?;
    if first.devices.1 + second.devices.1 > 0 {
        for pair in (0..count).map(|number| 16 + size * number) {
            first.check(budget, table, pair)?;
            second.check(budget, table, pair + first.size)?;
        }
    }
    Some(())
}

/// A rule for glyphs that stand beside each other.
fn context(budget: &mut Budget, table: Table, format: u16) -> Option<()> {
    match format {
        1 => at_base(budget, table, |budget, set| offsets(budget, set, rule_of_glyphs)),
        2 => {
            let count = table.size(6)?;
            budget.read(table, 8 + 2 * count)?;
            one(budget, table, 2, coverage)?;
            one(budget, table, 4, classes)?;
            each(budget, table, 8, count, |budget, set| offsets(budget, set, rule))
        }
        3 => {
            let (glyphs, lookups) = (table.size(2)?, table.size(4)?);
            called(budget, table, 6 + 2 * glyphs, lookups, glyphs)?;
            each(budget, table, 6, glyphs, coverage)
        }
        _ => None,
    }
}

fn rule(budget: &mut Budget, table: Table) -> Option<()> {
    let glyphs = table.size(0)?;
    called(budget, table, 4 + 2 * glyphs.checked_sub(1)?, table.size(2)?, glyphs)
}

/// The first glyph is that of the coverage.
fn rule_of_glyphs(budget: &mut Budget, table: Table) -> Option<()> {
    rule(budget, table)?;
    table.all_below(4, table.size(0)?.checked_sub(1)?, budget.counts.glyphs)
}

/// Reads a rule to its end, where it says which of its glyphs which other lookup changes.
fn called(budget: &mut Budget, rule: Table, at: usize, count: usize, glyphs: usize) -> Option<()> {
    budget.read(rule, at + 4 * count)?;
    (0..count).map(|number| at + 4 * number).try_for_each(|call| {
        rule.all_below(call, 1, glyphs)?;
        rule.all_below(call + 2, 1, budget.counts.lookups)
    })
}

/// The same, and also for what stands before and after.
fn chain(budget: &mut Budget, table: Table, format: u16) -> Option<()> {
    match format {
        1 => at_base(budget, table, |budget, set| offsets(budget, set, chain_rule_of_glyphs)),
        2 => {
            let count = table.size(10)?;
            budget.read(table, 12 + 2 * count)?;
            one(budget, table, 2, coverage)?;
            each(budget, table, 4, 3, classes)?;
            each(budget, table, 12, count, |budget, set| offsets(budget, set, chain_rule))
        }
        3 => {
            let mut at = 2;
            for _ in 0..3 {
                let count = table.size(at)?;
                each(budget, table, at + 2, count, coverage)?;
                at += 2 + 2 * count;
            }
            let glyphs = table.size(4 + 2 * table.size(2)?)?;
            called(budget, table, at + 2, table.size(at)?, glyphs)
        }
        _ => None,
    }
}

fn chain_rule(budget: &mut Budget, table: Table) -> Option<()> {
    let before = 2 + 2 * table.size(0)?;
    let count = table.size(before)?;
    let glyphs = before + 2 + 2 * count.checked_sub(1)?;
    let after = glyphs + 2 + 2 * table.size(glyphs)?;
    called(budget, table, after + 2, table.size(after)?, count)
}

fn chain_rule_of_glyphs(budget: &mut Budget, table: Table) -> Option<()> {
    chain_rule(budget, table)?;
    let mut at = 0;
    for in_coverage in [0, 1, 0] {
        let count = table.size(at)?.checked_sub(in_coverage)?;
        table.all_below(at + 2, count, budget.counts.glyphs)?;
        at += 2 + 2 * count;
    }
    Some(())
}

/// A number, and as many offsets.
fn offsets(budget: &mut Budget, table: Table, check: Check) -> Option<()> {
    let count = table.size(0)?;
    budget.read(table, 2 + 2 * count)?;
    each(budget, table, 2, count, check)
}

/// A number, and as many others.
fn words(budget: &mut Budget, table: Table) -> Option<()> {
    budget.read(table, 2 + 2 * table.size(0)?)
}

fn glyphs(budget: &mut Budget, table: Table) -> Option<()> {
    words(budget, table)?;
    table.all_below(2, table.size(0)?, budget.counts.glyphs)
}

/// A coverage, and a table for each of its glyphs.
fn glyph_list(budget: &mut Budget, table: Table, check: Check) -> Option<()> {
    let count = table.size(2)?;
    budget.read(table, 4 + 2 * count)?;
    covers(budget, table, 0, count)?;
    each(budget, table, 4, count, check)
}

fn mark_sets(budget: &mut Budget, table: Table) -> Option<()> {
    let count = table.size(2)?;
    budget.read(table, 4 + 4 * count)?;
    budget.counts.mark_sets = count;
    (0..count).try_for_each(|number| match table.long_size(4 + 4 * number)? {
        0 => Some(()),
        offset => {
            budget.count_group();
            coverage(budget, table.from(offset)?)
        }
    })
}

fn caret(budget: &mut Budget, table: Table) -> Option<()> {
    match table.u16(0)? {
        1 | 2 => budget.read(table, 4),
        3 => {
            budget.read(table, 6)?;
            one(budget, table, 4, device)
        }
        _ => None,
    }
}

/// Small changes for single sizes of text, or a place in the store of variations.
fn device(budget: &mut Budget, table: Table) -> Option<()> {
    match table.u16(4)? {
        format @ 1..=3 => {
            let sizes = table.size(2)?.checked_sub(table.size(0)?)? + 1;
            budget.read(table, 6 + 2 * (sizes << format).div_ceil(16))
        }
        0x8000 => {
            budget.read(table, 6)?;
            budget.counts.changes.has(table.size(0)?, table.size(2)?)
        }
        _ => None,
    }
}

/// Glyphs without entries, so it does no harm if one is there twice, as in many fonts: at the end of a range and at the
/// start of the next, or next to itself.
fn coverage(budget: &mut Budget, table: Table) -> Option<()> {
    let count = table.size(2)?;
    match table.u16(0)? {
        1 => {
            budget.read(table, 4 + 2 * count)?;
            budget.spend_glyphs(count)?;
            table.all_below(4, count, budget.counts.glyphs)?;
            (0..count).filter_map(|number| table.size(4 + 2 * number)).is_sorted().then_some(())
        }
        2 => ranges(budget, table, 0, |_, _, _| true),
        _ => None,
    }
}

/// Checks the coverage whose offset is at this place. It has to have as many glyphs as there are entries for them:
/// readers look up an entry by the place of its glyph.
fn covers(budget: &mut Budget, table: Table, at: usize, count: usize) -> Option<()> {
    match table.size(at)? {
        0 => (count == 0).then_some(()),
        offset => (count_covered(budget, table.from(offset)?, |_, _| true)? == count).then_some(()),
    }
}

/// Every glyph has to exist, and `fits` sees them all, from one to another.
fn count_covered(budget: &mut Budget, table: Table, fits: impl Fn(usize, usize) -> bool) -> Option<usize> {
    let count = table.size(2)?;
    match table.u16(0)? {
        1 => {
            budget.read(table, 4 + 2 * count)?;
            budget.spend_glyphs(count)?;
            table.all_below(4, count, budget.counts.glyphs)?;
            let mut glyphs = (0..count).filter_map(|number| table.size(4 + 2 * number));
            let mut last = None;
            glyphs.all(|glyph| last.replace(glyph) < Some(glyph) && fits(glyph, glyph)).then_some(count)
        }
        2 => {
            let mut covered = 0;
            ranges(budget, table, 1, |start, end, first| {
                let fits = first == covered && fits(start, end);
                covered += end - start + 1;
                fits
            })?;
            Some(covered)
        }
        _ => None,
    }
}

/// Which kind each glyph belongs to.
fn classes(budget: &mut Budget, table: Table) -> Option<()> {
    match table.u16(0)? {
        1 => {
            let (start, count) = (table.size(2)?, table.size(4)?);
            budget.read(table, 6 + 2 * count)?;
            budget.spend_glyphs(count)?;
            (count == 0 || start + count <= budget.counts.glyphs).then_some(())
        }
        2 => ranges(budget, table, 1, |_, _, _| true),
        _ => None,
    }
}

/// Ranges of glyphs, each with a number. The next one starts at least this far from the end of the last. If they overlap,
/// a few bytes stand for billions of glyphs.
fn ranges(
    budget: &mut Budget,
    table: Table,
    distance: usize,
    mut fits: impl FnMut(usize, usize, usize) -> bool,
) -> Option<()> {
    let count = table.size(2)?;
    budget.read(table, 4 + 6 * count)?;
    let mut next = 0;
    for range in (0..count).map(|number| 4 + 6 * number) {
        let (start, end) = (table.size(range)?, table.size(range + 2)?);
        if start < next || end < start || end >= budget.counts.glyphs || !fits(start, end, table.size(range + 4)?) {
            return None;
        }
        budget.spend_glyphs(end - start + 1)?;
        next = end + distance;
    }
    Some(())
}
