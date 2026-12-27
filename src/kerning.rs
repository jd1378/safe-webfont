//! Distances between pairs of letters.

use std::collections::BTreeSet;

use write_fonts::tables::gpos::{ExtensionSubtable, Gpos, PairPos, PairPosFormat2, PositionLookup};
use write_fonts::tables::layout::ClassDef;

/// Real fonts have rows for kinds of letters that no letter belongs to. `write-fonts` counts the kinds, and refuses such
/// fonts. Returns nothing if a letter belongs to a kind without a row.
pub fn drop_unused_kinds(gpos: &mut Gpos) -> Option<()> {
    let lookups = gpos.lookup_list.as_mut().map(|list| &mut list.lookups);
    for lookup in lookups.into_iter().flatten() {
        match &mut **lookup {
            PositionLookup::Pair(lookup) => lookup.subtables.iter_mut().try_for_each(|table| drop_in(table))?,
            PositionLookup::Extension(lookup) => {
                lookup.subtables.iter_mut().try_for_each(|table| match &mut **table {
                    ExtensionSubtable::Pair(table) => drop_in(&mut table.extension),
                    _ => Some(()),
                })?
            }
            _ => {}
        }
    }
    Some(())
}

fn drop_in(pairs: &mut PairPos) -> Option<()> {
    let PairPos::Format2(PairPosFormat2 { class_def1, class_def2, class1_records: rows, .. }) = pairs else {
        return Some(());
    };
    let (first, second) = (number_again(class_def1), number_again(class_def2));
    keep_only(rows, &first)?;
    rows.iter_mut().try_for_each(|row| keep_only(&mut row.class2_records, &second))
}

/// Numbers the kinds without gaps, and returns the old numbers of those that have letters. Kind 0 is every other letter.
fn number_again(kinds: &mut ClassDef) -> Vec<u32> {
    let used: BTreeSet<u32> = kinds.iter().map(|(_, kind)| kind).chain([0]).collect();
    let used: Vec<u32> = used.into_iter().collect();
    *kinds = kinds.iter().map(|(glyph, kind)| (glyph, used.partition_point(|known| *known < kind) as u32)).collect();
    used
}

fn keep_only<T>(rows: &mut Vec<T>, wanted: &[u32]) -> Option<()> {
    if *wanted.last()? as usize >= rows.len() {
        return None;
    }
    let mut number = 0..;
    rows.retain(|_| number.next().is_some_and(|number| wanted.binary_search(&number).is_ok()));
    Some(())
}
