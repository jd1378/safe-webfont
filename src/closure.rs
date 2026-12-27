//! Which glyphs can take the place of others.
//!
//! The library can search for them too. But it stops after some steps, and it skips rules that move a row of glyphs by
//! a few numbers. So glyphs that a text needs would become empty.

use write_fonts::read::ReadError;
use write_fonts::read::collections::IntSet;
use write_fonts::read::tables::gsub::{
    AlternateSubst, Gsub, LigatureSubst, MultipleSubst, ReverseChainSingleSubst, SingleSubst, SubstitutionSubtables,
};
use write_fonts::read::types::{BigEndian, GlyphId, GlyphId16};

#[derive(Default)]
struct Rules {
    /// A glyph, and one that can take its place.
    changes: Vec<(u16, u16)>,
    /// How many parts are still missing, and the glyph that they become together.
    ligatures: Vec<(usize, u16)>,
    /// A glyph, and the number of a ligature that it is a part of.
    parts: Vec<(u16, usize)>,
}

/// Adds every glyph that the rules can make out of these.
pub fn follow_rules(gsub: &Gsub, kept: &mut IntSet<GlyphId>, count: u32) -> Result<(), ReadError> {
    let mut rules = Rules::read(gsub)?;
    let mut open: Vec<GlyphId> = kept.iter().collect();
    while let Some(glyph) = open.pop() {
        let Ok(glyph) = u16::try_from(glyph.to_u32()) else { continue };
        let mut found: Vec<u16> = starting_with(&rules.changes, glyph).collect();
        for ligature in starting_with(&rules.parts, glyph) {
            let (missing, whole) = &mut rules.ligatures[ligature];
            *missing -= 1;
            if *missing == 0 {
                found.push(*whole);
            }
        }
        let found = found.into_iter().map(GlyphId::from);
        open.extend(found.filter(|glyph| glyph.to_u32() < count && kept.insert(*glyph)));
    }
    Ok(())
}

fn starting_with<T: Copy>(sorted: &[(u16, T)], glyph: u16) -> impl Iterator<Item = T> {
    let start = sorted.partition_point(|(from, _)| *from < glyph);
    sorted[start..].iter().take_while(move |(from, _)| *from == glyph).map(|(_, to)| *to)
}

impl Rules {
    fn read(gsub: &Gsub) -> Result<Self, ReadError> {
        let mut rules = Self::default();
        let Some(list) = present(gsub.lookup_list())? else { return Ok(rules) };
        for lookup in list.lookups().iter() {
            let Some(lookup) = present(lookup)? else { continue };
            match lookup.subtables()? {
                SubstitutionSubtables::Single(tables) => tables.iter().try_for_each(|table| rules.single(table))?,
                SubstitutionSubtables::Multiple(tables) => tables.iter().try_for_each(|table| rules.multiple(table))?,
                SubstitutionSubtables::Alternate(tables) => {
                    tables.iter().try_for_each(|table| rules.alternate(table))?
                }
                SubstitutionSubtables::Ligature(tables) => tables.iter().try_for_each(|table| rules.ligature(table))?,
                SubstitutionSubtables::Reverse(tables) => tables.iter().try_for_each(|table| rules.reverse(table))?,
                // These only call others in some context, and the others are followed for every glyph anyway.
                SubstitutionSubtables::Contextual(_) | SubstitutionSubtables::ChainContextual(_) => {}
                SubstitutionSubtables::EmptyExtension => {}
            }
        }
        rules.changes.sort_unstable();
        rules.parts.sort_unstable();
        Ok(rules)
    }

    fn change(&mut self, from: GlyphId, to: &[BigEndian<GlyphId16>]) {
        if let Ok(from) = u16::try_from(from.to_u32()) {
            self.changes.extend(to.iter().map(|to| (from, to.get().to_u16())));
        }
    }

    fn single(&mut self, table: Result<SingleSubst, ReadError>) -> Result<(), ReadError> {
        match present(table)? {
            Some(SingleSubst::Format1(table)) => {
                let Some(coverage) = present(table.coverage())? else { return Ok(()) };
                let glyphs = coverage.iter().filter_map(|glyph| u16::try_from(glyph.to_u32()).ok());
                self.changes.extend(glyphs.map(|from| (from, from.wrapping_add_signed(table.delta_glyph_id()))));
            }
            Some(SingleSubst::Format2(table)) => {
                let Some(coverage) = present(table.coverage())? else { return Ok(()) };
                let new = table.substitute_glyph_ids().chunks(1);
                coverage.iter().zip(new).for_each(|(from, to)| self.change(from, to));
            }
            _ => {}
        }
        Ok(())
    }

    fn multiple(&mut self, table: Result<MultipleSubst, ReadError>) -> Result<(), ReadError> {
        let Some(MultipleSubst::Format1(table)) = present(table)? else { return Ok(()) };
        let Some(coverage) = present(table.coverage())? else { return Ok(()) };
        for (from, new) in coverage.iter().zip(table.sequences().iter()) {
            if let Some(new) = present(new)? {
                self.change(from, new.substitute_glyph_ids());
            }
        }
        Ok(())
    }

    fn alternate(&mut self, table: Result<AlternateSubst, ReadError>) -> Result<(), ReadError> {
        let Some(AlternateSubst::Format1(table)) = present(table)? else { return Ok(()) };
        let Some(coverage) = present(table.coverage())? else { return Ok(()) };
        for (from, new) in coverage.iter().zip(table.alternate_sets().iter()) {
            if let Some(new) = present(new)? {
                self.change(from, new.alternate_glyph_ids());
            }
        }
        Ok(())
    }

    fn reverse(&mut self, table: Result<ReverseChainSingleSubst, ReadError>) -> Result<(), ReadError> {
        let Some(ReverseChainSingleSubst::Format1(table)) = present(table)? else { return Ok(()) };
        let Some(coverage) = present(table.coverage())? else { return Ok(()) };
        coverage.iter().zip(table.substitute_glyph_ids().chunks(1)).for_each(|(from, to)| self.change(from, to));
        Ok(())
    }

    fn ligature(&mut self, table: Result<LigatureSubst, ReadError>) -> Result<(), ReadError> {
        let Some(LigatureSubst::Format1(table)) = present(table)? else { return Ok(()) };
        let Some(coverage) = present(table.coverage())? else { return Ok(()) };
        for (first, set) in coverage.iter().zip(table.ligature_sets().iter()) {
            let (Some(set), Ok(first)) = (present(set)?, u16::try_from(first.to_u32())) else { continue };
            for ligature in set.ligatures().iter() {
                let Some(ligature) = present(ligature)? else { continue };
                let others = ligature.component_glyph_ids();
                let number = self.ligatures.len();
                self.parts.push((first, number));
                self.parts.extend(others.iter().map(|part| (part.get().to_u16(), number)));
                self.ligatures.push((1 + others.len(), ligature.ligature_glyph().to_u16()));
            }
        }
        Ok(())
    }
}

/// An offset of zero means that there is no table.
fn present<T>(table: Result<T, ReadError>) -> Result<Option<T>, ReadError> {
    match table {
        Err(ReadError::NullOffset) => Ok(None),
        table => table.map(Some),
    }
}
