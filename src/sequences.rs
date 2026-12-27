//! Characters that look different with a selector behind them, such as an ideograph in the form of another country.

use std::collections::BTreeMap;
use std::ops::RangeInclusive;

use write_fonts::read::tables::cmap::{Cmap, CmapSubtable as OldSubtable, PlatformId};
use write_fonts::read::types::{GlyphId, Uint24};
use write_fonts::tables::cmap::{
    CmapSubtable, DefaultUvs, EncodingRecord, NonDefaultUvs, UnicodeRange, UvsMapping, VariationSelector,
};

/// Fonts for all of East Asia have some ten thousand.
const MAX_SEQUENCES: usize = 1 << 20;
const SELECTORS: [RangeInclusive<u32>; 3] = [0x180b..=0x180f, 0xfe00..=0xfe0f, 0xe0100..=0xe01ef];
const ENCODING: u16 = 5;

/// For each selector, the characters that it goes with. Those without a glyph look as they do alone.
#[derive(Default)]
pub struct Sequences(BTreeMap<u32, BTreeMap<char, Option<u16>>>);

impl Sequences {
    /// The sequences of these characters, in a font with so many glyphs. Nothing if there are too many.
    pub fn read(cmap: &Cmap, characters: &BTreeMap<char, GlyphId>, count: u32) -> Option<Self> {
        let mut all = Self::default();
        let mut records = cmap.encoding_records().iter();
        let record =
            records.find(|record| (record.platform_id(), record.encoding_id()) == (PlatformId::Unicode, ENCODING));
        let Some(Ok(OldSubtable::Format14(table))) = record.map(|record| record.subtable(cmap.offset_data())) else {
            return Some(all);
        };
        let mut left = MAX_SEQUENCES;
        for record in table.var_selector() {
            let selector = record.var_selector().to_u32();
            if !SELECTORS.iter().any(|range| range.contains(&selector)) {
                continue;
            }
            let forms = all.0.entry(selector).or_default();
            let mut add = |code: u32, glyph: Option<u16>| {
                if let Some(character) = char::from_u32(code).filter(|character| characters.contains_key(character)) {
                    forms.entry(character).or_insert(glyph);
                }
            };
            if let Some(Ok(usual)) = record.default_uvs(table.offset_data()) {
                for range in usual.ranges() {
                    left = left.checked_sub(1 + usize::from(range.additional_count()))?;
                    let start = range.start_unicode_value().to_u32();
                    (start..=start + u32::from(range.additional_count())).for_each(|code| add(code, None));
                }
            }
            if let Some(Ok(special)) = record.non_default_uvs(table.offset_data()) {
                left = left.checked_sub(special.uvs_mapping().len())?;
                let forms = special.uvs_mapping().iter().filter(|form| u32::from(form.glyph_id()) < count);
                forms.for_each(|form| add(form.unicode_value().to_u32(), Some(form.glyph_id())));
            }
        }
        all.0.retain(|_, forms| !forms.is_empty());
        Some(all)
    }

    /// The glyphs that only a selector leads to.
    pub fn glyphs(&self) -> impl Iterator<Item = GlyphId> {
        self.0.values().flat_map(BTreeMap::values).flatten().map(|glyph| GlyphId::from(*glyph))
    }

    /// Nothing if there are no sequences.
    pub fn write(&self) -> Option<EncodingRecord> {
        let selectors: Vec<_> = self
            .0
            .iter()
            .map(|(selector, forms)| {
                let mut usual: Vec<UnicodeRange> = Vec::new();
                let mut special = Vec::new();
                for (character, glyph) in forms {
                    let code = u32::from(*character);
                    match (glyph, usual.last_mut()) {
                        (Some(glyph), _) => special.push(UvsMapping::new(Uint24::new(code), *glyph)),
                        (None, Some(range))
                            if range.additional_count < u8::MAX
                                && range.start_unicode_value.to_u32() + u32::from(range.additional_count) + 1
                                    == code =>
                        {
                            range.additional_count += 1;
                        }
                        (None, _) => usual.push(UnicodeRange::new(Uint24::new(code), 0)),
                    }
                }
                let usual = (!usual.is_empty()).then(|| DefaultUvs::new(usual.len() as u32, usual));
                let special = (!special.is_empty()).then(|| NonDefaultUvs::new(special.len() as u32, special));
                VariationSelector::new(Uint24::new(*selector), usual, special)
            })
            .collect();
        let table = (!selectors.is_empty()).then(|| CmapSubtable::format_14(selectors))?;
        Some(EncodingRecord::new(PlatformId::Unicode, ENCODING, table))
    }
}
