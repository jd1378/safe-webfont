//! Distances between pairs of letters, and places for marks.

use std::collections::BTreeSet;

use write_fonts::read::types::GlyphId16;
use write_fonts::tables::gpos::{
    AnchorTable, ExtensionSubtable, Gpos, MarkArray, MarkBasePos, MarkLigPos, MarkMarkPos, PairPos, PairPosFormat1,
    PairPosFormat2, PairSet, PositionLookup,
};
use write_fonts::tables::layout::{ClassDef, CoverageTable};
use write_fonts::{NullableOffsetMarker, OffsetMarker};

/// Real fonts have rows for kinds of letters that no letter belongs to. `write-fonts` counts the kinds, and refuses such
/// fonts. For kinds of marks, it would write rows of a wrong length. Returns nothing if a letter belongs to a kind without
/// a row.
pub fn drop_unused_kinds(gpos: &mut Gpos) -> Option<()> {
    let lookups = gpos.lookup_list.as_mut().map(|list| &mut list.lookups);
    for lookup in lookups.into_iter().flatten() {
        match &mut **lookup {
            PositionLookup::Pair(lookup) => lookup.subtables.iter_mut().try_for_each(|table| drop_in(table))?,
            PositionLookup::MarkToBase(lookup) => lookup.subtables.iter_mut().try_for_each(|table| on_bases(table))?,
            PositionLookup::MarkToLig(lookup) => {
                lookup.subtables.iter_mut().try_for_each(|table| on_ligatures(table))?
            }
            PositionLookup::MarkToMark(lookup) => lookup.subtables.iter_mut().try_for_each(|table| on_marks(table))?,
            PositionLookup::Extension(lookup) => {
                lookup.subtables.iter_mut().try_for_each(|table| match &mut **table {
                    ExtensionSubtable::Pair(table) => drop_in(&mut table.extension),
                    ExtensionSubtable::MarkToBase(table) => on_bases(&mut table.extension),
                    ExtensionSubtable::MarkToLig(table) => on_ligatures(&mut table.extension),
                    ExtensionSubtable::MarkToMark(table) => on_marks(&mut table.extension),
                    _ => Some(()),
                })?
            }
            _ => {}
        }
    }
    Some(())
}

fn drop_in(pairs: &mut PairPos) -> Option<()> {
    match pairs {
        PairPos::Format1(table) => {
            drop_empty_sets(table);
            Some(())
        }
        PairPos::Format2(PairPosFormat2 { class_def1, class_def2, class1_records: rows, .. }) => {
            let (first, second) = (number_again(class_def1), number_again(class_def2));
            keep_only(rows, &first)?;
            rows.iter_mut().try_for_each(|row| keep_only(&mut row.class2_records, &second))
        }
        _ => None,
    }
}

/// `write-fonts` looks at the first pair of the first letter to see which numbers all pairs have. A letter without pairs
/// changes nothing.
fn drop_empty_sets(table: &mut PairPosFormat1) {
    let mut sets = std::mem::take(&mut table.pair_sets);
    let has_pairs = |set: &OffsetMarker<PairSet>| !set.pair_value_records.is_empty();
    let letters = table.coverage.iter().zip(&sets).filter(|(_, set)| has_pairs(set));
    let letters: CoverageTable = letters.map(|(glyph, _)| GlyphId16::new(glyph.to_u32() as u16)).collect();
    sets.retain(has_pairs);
    (table.coverage, table.pair_sets) = (letters.into(), sets);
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

fn on_bases(table: &mut MarkBasePos) -> Option<()> {
    let MarkBasePos::Format1(table) = table else { return None };
    let rows = table.base_array.base_records.iter_mut().map(|base| &mut base.base_anchors);
    drop_unused_marks(&mut table.mark_array, rows)
}

fn on_ligatures(table: &mut MarkLigPos) -> Option<()> {
    let MarkLigPos::Format1(table) = table else { return None };
    let parts = table.ligature_array.ligature_attaches.iter_mut().flat_map(|ligature| &mut ligature.component_records);
    drop_unused_marks(&mut table.mark_array, parts.map(|part| &mut part.ligature_anchors))
}

fn on_marks(table: &mut MarkMarkPos) -> Option<()> {
    let MarkMarkPos::Format1(table) = table else { return None };
    let rows = table.mark2_array.mark2_records.iter_mut().map(|mark| &mut mark.mark2_anchors);
    drop_unused_marks(&mut table.mark1_array, rows)
}

/// Every row has one place for each kind of mark.
fn drop_unused_marks<'a>(
    marks: &mut MarkArray,
    mut rows: impl Iterator<Item = &'a mut Vec<NullableOffsetMarker<AnchorTable>>>,
) -> Option<()> {
    let used: BTreeSet<u32> = marks.mark_records.iter().map(|mark| mark.mark_class.into()).collect();
    let used: Vec<u32> = used.into_iter().collect();
    for mark in &mut marks.mark_records {
        mark.mark_class = used.partition_point(|known| *known < mark.mark_class.into()) as u16;
    }
    if used.is_empty() {
        rows.for_each(Vec::clear);
        return Some(());
    }
    rows.try_for_each(|row| keep_only(row, &used))
}
