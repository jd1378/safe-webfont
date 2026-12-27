//! Reads the tables that browsers need, and writes them anew.

use std::collections::{BTreeMap, BTreeSet};

use write_fonts::from_obj::ToOwnedTable;
use write_fonts::read::collections::IntSet;
use write_fonts::read::tables::cmap::{CmapSubtable, PlatformId};
use write_fonts::read::tables::fvar::VariationAxisRecord;
use write_fonts::read::tables::glyf::{Glyf as OldGlyf, Glyph as OldGlyph};
use write_fonts::read::tables::head::Flags;
use write_fonts::read::tables::layout::{FeatureList, ScriptList};
use write_fonts::read::tables::loca::Loca as OldLoca;
use write_fonts::read::types::{GlyphId, NameId, Tag, Version16Dot16};
use write_fonts::read::{FontRef, ReadError, TableProvider, TopLevelTable};
use write_fonts::tables::cmap::Cmap;
use write_fonts::tables::glyf::{Glyf, GlyfLocaBuilder, Glyph};
use write_fonts::tables::loca::{Loca, LocaFormat};
use write_fonts::tables::name::{Name, NameRecord};
use write_fonts::tables::post::Post;
use write_fonts::tables::{
    avar::Avar, fvar::Fvar, gdef::Gdef, gpos::Gpos, gsub::Gsub, head::Head, hhea::Hhea, hmtx::Hmtx, hvar::Hvar,
    maxp::Maxp, mvar::Mvar, os2::Os2,
};
use write_fonts::validate::Validate;
use write_fonts::{FontBuilder, FontWrite};

use crate::bytes::{Budget, Table};
use crate::sequences::Sequences;
use crate::sizes::Sizes;
use crate::{Error, Webfont, closure, kerning, layout, letters, pack, unpack, variations};

const MAX_NAME: usize = 100;
/// Licences can be long texts.
const MAX_TEXT: usize = 5000;
/// Translations of all texts together. Many can share the same bytes.
const MAX_TEXTS: usize = 2000;
/// Real fonts have up to 20 or so.
const MAX_AXES: usize = 64;
/// Real fonts have fewer than ten.
const MAX_CHARACTER_TABLES: usize = 32;
/// Browsers use the first of these that a font has, so it is right if they contradict each other. Characters that only
/// another one has stay too. In all other tables, which are for old systems, the same numbers mean other characters.
const CHARACTER_TABLES: [(PlatformId, u16); 9] = [
    SYMBOLS,
    (PlatformId::Windows, 10),
    (PlatformId::Unicode, 6),
    (PlatformId::Unicode, 4),
    (PlatformId::Windows, 1),
    (PlatformId::Unicode, 3),
    (PlatformId::Unicode, 2),
    (PlatformId::Unicode, 1),
    (PlatformId::Unicode, 0),
];
/// For fonts with a picture on every key. The keys have the numbers from U+F020 on.
const SYMBOLS: (PlatformId, u16) = (PlatformId::Windows, 0);
/// Every character that there is, twice.
const MAX_CHARACTERS: usize = 2 * 0x110000;

pub fn rebuild(file: &[u8], keep: Option<&BTreeSet<char>>) -> Result<Webfont, Error> {
    let font = FontRef::new(file).map_err(|_| Error::Damaged("table directory"))?;
    let glyf = font.glyf().map_err(damaged("glyf"))?;
    let loca = font.loca(None).map_err(damaged("loca"))?;
    let mut maxp: Maxp = font.maxp().map_err(damaged("maxp"))?.to_owned_table();

    check_loca(&loca, &glyf, usize::from(maxp.num_glyphs)).ok_or(Error::Damaged("loca"))?;
    let axes = axes(&font)?;
    check_layout(&font, axes, maxp.num_glyphs.into())?;

    let mut characters = characters(&font, keep, u32::from(maxp.num_glyphs))?;
    drop_colour_only(&font, &loca, &glyf, &mut characters)?;
    let sequences = font.cmap().ok().and_then(|cmap| Sequences::read(&cmap, &characters, maxp.num_glyphs.into()));
    let sequences = sequences.ok_or(Error::Damaged("cmap"))?;
    let wanted = characters.values().copied().chain(sequences.glyphs());
    let kept = kept_glyphs(&font, &loca, &glyf, wanted, u32::from(maxp.num_glyphs))?;
    let mut sizes = Sizes::new(&loca, &glyf);
    let (new_glyf, new_loca, format, movable) = outlines(&loca, &glyf, &kept, u32::from(maxp.num_glyphs), &mut sizes)?;

    let mut head: Head = font.head().map_err(damaged("head"))?.to_owned_table();
    // WOFF2 asks for this: the tables are no longer those that somebody may have signed.
    head.flags |= Flags::LOSSLESS_TRANSFORMED_FONT_DATA;
    head.index_to_loc_format = i16::from(format == LocaFormat::Long);
    without_code(&mut maxp);
    sizes.announce(&mut maxp);
    const MAGIC: u32 = 0x5f0f_3cf5;
    let has_box = head.x_min <= head.x_max && head.y_min <= head.y_max;
    if head.magic_number != MAGIC || !has_box || !(16..=16384).contains(&head.units_per_em) {
        return Err(Error::Damaged("head"));
    }
    let hhea: Hhea = font.hhea().map_err(damaged("hhea"))?.to_owned_table();
    let mut hmtx: Hmtx = font.hmtx().map_err(damaged("hmtx"))?.to_owned_table();
    // Each glyph has a width of its own, or that of the last one with a width.
    let without_width = maxp.num_glyphs.checked_sub(hhea.number_of_h_metrics).ok_or(Error::Damaged("hhea"))?;
    hmtx.left_side_bearings.truncate(without_width.into());
    if hmtx.h_metrics.is_empty()
        || hmtx.h_metrics.len() != usize::from(hhea.number_of_h_metrics)
        || hmtx.left_side_bearings.len() != usize::from(without_width)
    {
        return Err(Error::Damaged("hmtx"));
    }
    let os2: Os2 = font.os2().map_err(damaged("OS/2"))?.to_owned_table();
    let cmap = Cmap::from_mappings(characters.iter().map(|(character, glyph)| (*character, *glyph)));
    let mut cmap = cmap.map_err(|_| Error::Damaged("cmap"))?;
    cmap.encoding_records.extend(sequences.write());
    cmap.encoding_records.sort_by_key(|record| (record.platform_id, record.encoding_id));
    let texts = texts(&font);

    let mut new = FontBuilder::new();
    add(&mut new, &head)?;
    add(&mut new, &hhea)?;
    add(&mut new, &hmtx)?;
    add(&mut new, &maxp)?;
    add(&mut new, &os2)?;
    add(&mut new, &cmap)?;
    add(&mut new, &names(&texts))?;
    if movable.iter().all(|parts| *parts == 0) {
        // Browsers refuse a font without a single byte here, also if it has only a space to show.
        new.add_raw(Glyf::TAG, vec![0]);
    } else {
        add(&mut new, &new_glyf)?;
    }
    add(&mut new, &new_loca)?;
    let post = font.post().unwrap_or_default();
    add(
        &mut new,
        &Post {
            // Without the names of the glyphs.
            version: Version16Dot16::VERSION_3_0,
            italic_angle: post.italic_angle(),
            underline_position: post.underline_position(),
            underline_thickness: post.underline_thickness(),
            is_fixed_pitch: post.is_fixed_pitch(),
            ..Default::default()
        },
    )?;
    // Smooth at every size, as it should be without code for hinting.
    new.add_raw(Tag::new(b"gasp"), vec![0, 1, 0, 1, 0xff, 0xff, 0, 0x0a]);

    if font.data_for_tag(Gpos::TAG).is_some() {
        let mut gpos: Gpos = font.gpos().map_err(damaged("GPOS"))?.to_owned_table();
        kerning::drop_unused_kinds(&mut gpos).ok_or(Error::Damaged("GPOS"))?;
        add(&mut new, &gpos)?;
    }
    macro_rules! copy {
        ($($read:ident: $table:ty),*) => {$(
            if font.data_for_tag(<$table>::TAG).is_some() {
                let table: $table = font.$read().map_err(damaged(stringify!($read)))?.to_owned_table();
                add(&mut new, &table)?;
            }
        )*};
    }
    copy!(gdef: Gdef, gsub: Gsub);
    // Without axes, nothing can use the other tables.
    if let Some(axes) = axes {
        let mut fvar: Fvar = font.fvar().map_err(damaged("fvar"))?.to_owned_table();
        // Names for menus in design programs.
        fvar.axis_instance_arrays.instances.clear();
        add(&mut new, &fvar)?;
        copy!(hvar: Hvar, mvar: Mvar);
        if font.data_for_tag(Avar::TAG).is_some() {
            add(&mut new, &avar(&font, axes)?)?;
        }
        if let Some(gvar) = font.data_for_tag(GVAR) {
            let gvar = variations::rebuild(Table(gvar.as_bytes()), axes, &kept, &movable);
            new.add_raw(GVAR, gvar.ok_or(Error::Damaged("gvar"))?);
        }
    }

    let new = new.build();
    let new = FontRef::new(&new).map_err(|_| Error::Damaged("table directory"))?;
    let woff2 = pack::pack(&new).map_err(|_| Error::Damaged("compression"))?;
    // Browsers refuse files that become more than a hundred times larger, and so does our reader.
    unpack::unpack(&woff2, usize::MAX)?;
    Ok(Webfont {
        woff2,
        name: family(&texts),
        weights: weights(&font, os2.us_weight_class)?,
        characters: characters.into_keys().collect(),
    })
}

const GVAR: Tag = Tag::new(b"gvar");

/// If the outlines go back in the file, many glyphs can share the same bytes, and each gets a copy.
fn check_loca(loca: &OldLoca, glyf: &OldGlyf, count: usize) -> Option<()> {
    let end = u32::try_from(glyf.offset_data().len()).ok()?;
    let mut last = 0;
    let mut offsets = (0..=count).map(|glyph| loca.get_raw(glyph));
    offsets.all(|offset| offset.is_some_and(|offset| std::mem::replace(&mut last, offset) <= offset)).then_some(())?;
    (last <= end).then_some(())
}

/// How many ways there are to change the font, such as its weight. Nothing if it does not change.
fn axes(font: &FontRef) -> Result<Option<usize>, Error> {
    if font.data_for_tag(Fvar::TAG).is_none() {
        return Ok(None);
    }
    let axes = font.fvar().and_then(|fvar| fvar.axes()).map_err(damaged("fvar"))?;
    let is_fine = |axis: &VariationAxisRecord| {
        axis.min_value() <= axis.default_value() && axis.default_value() <= axis.max_value()
    };
    if !(1..=MAX_AXES).contains(&axes.len()) || !axes.iter().all(is_fine) {
        return Err(Error::Damaged("fvar"));
    }
    Ok(Some(axes.len()))
}

/// Everything that comes before the first copy of these tables.
fn check_layout(font: &FontRef, axes: Option<usize>, glyphs: usize) -> Result<(), Error> {
    let mut budget = Budget::new(glyphs);
    let mut check = |name: &'static str, check: &dyn Fn(&mut Budget, Table) -> Option<()>| {
        let table = font.table_directory().table_records().iter().find(|table| table.tag() == *name);
        let Some(table) = table.and_then(|table| font.data_for_tag(table.tag())) else { return Ok(()) };
        check(&mut budget, Table(table.as_bytes())).ok_or(Error::Damaged(name))
    };
    check("GDEF", &|budget, table| layout::gdef(budget, table, axes))?;
    check("GSUB", &|budget, table| layout::gsub(budget, table, axes))?;
    check("GPOS", &|budget, table| layout::gpos(budget, table, axes))?;
    if let Some(axes) = axes {
        check("HVAR", &|budget, table| variations::hvar(budget, table, axes))?;
        check("MVAR", &|budget, table| variations::mvar(budget, table, axes))?;
    }
    Ok(())
}

fn avar(font: &FontRef, axes: usize) -> Result<Avar, Error> {
    let old = font.avar().map_err(damaged("avar"))?;
    // Version 2 has a store that can grow without end, and our reader mixes it up with the axes.
    if (old.version().major, old.version().minor) != (1, 0) {
        return Err(Error::Damaged("avar"));
    }
    let mut new: Avar = old.to_owned_table();
    // Our reader goes on to the end of the table, and takes what stands there for more axes.
    new.axis_segment_maps.truncate(axes);
    if usize::from(old.axis_count()) != axes || new.axis_segment_maps.len() != axes {
        return Err(Error::Damaged("avar"));
    }
    Ok(new)
}

fn damaged(part: &'static str) -> impl Fn(ReadError) -> Error {
    move |_| Error::Damaged(part)
}

fn add<T: FontWrite + Validate + TopLevelTable>(new: &mut FontBuilder, table: &T) -> Result<(), Error> {
    new.add_table(table).map(|_| ()).map_err(|_| Error::Damaged("rules between tables"))
}

/// The characters that stay, with their glyphs.
fn characters(font: &FontRef, keep: Option<&BTreeSet<char>>, count: u32) -> Result<BTreeMap<char, GlyphId>, Error> {
    let cmap = font.cmap().map_err(damaged("cmap"))?;
    if cmap.encoding_records().len() > MAX_CHARACTER_TABLES {
        return Err(Error::Damaged("cmap"));
    }
    let mut all = BTreeMap::new();
    let mut seen = BTreeSet::new();
    let mut left = MAX_CHARACTERS;
    for (platform, encoding) in CHARACTER_TABLES {
        let mut records = cmap.encoding_records().iter();
        let record = records.find(|record| (record.platform_id(), record.encoding_id()) == (platform, encoding));
        let Some(record) = record.filter(|record| seen.insert(record.subtable_offset())) else { continue };
        let is_symbol = (platform, encoding) == SYMBOLS;
        let Ok(table) = record.subtable(cmap.offset_data()) else { continue };
        let pairs: Box<dyn Iterator<Item = (u32, GlyphId)>> = match &table {
            CmapSubtable::Format4(table) => Box::new(table.iter()),
            CmapSubtable::Format12(table) => {
                let mut next = 0;
                for group in table.groups() {
                    let (start, end) = (group.start_char_code(), group.end_char_code());
                    if start < next || end < start || end > u32::from(char::MAX) {
                        return Err(Error::Damaged("cmap"));
                    }
                    next = end + 1;
                }
                Box::new(table.iter())
            }
            _ => continue,
        };
        for (code, glyph) in pairs {
            left = left.checked_sub(1).ok_or(Error::Damaged("cmap"))?;
            // Pages can also write such a picture as the letter of its key.
            let key = code.checked_sub(0xf000).filter(|key| is_symbol && (0x20..=0xff).contains(key));
            for character in [Some(code), key].into_iter().flatten().filter_map(char::from_u32) {
                // The last two are not characters. In tables of 16 bits, they mark the end.
                if glyph != GlyphId::NOTDEF && glyph.to_u32() < count && !matches!(character, '\u{fffe}' | '\u{ffff}') {
                    all.entry(character).or_insert(glyph);
                }
            }
        }
    }
    if let Some(keep) = keep {
        if !keep.iter().any(|character| all.contains_key(character)) {
            return Err(Error::NoCharacters);
        }
        let keep = letters::looked_up(keep);
        let gsub = font.gsub().map(|table| tags(table.script_list(), table.feature_list()));
        let gpos = font.gpos().map(|table| tags(table.script_list(), table.feature_list()));
        let forms = letters::ready_forms(&keep, &gsub.unwrap_or_default(), &gpos.unwrap_or_default());
        all.retain(|character, _| keep.contains(character) || forms.iter().any(|range| range.contains(character)));
    }
    if all.is_empty() { Err(Error::NoCharacters) } else { Ok(all) }
}

/// Without its colours, a character that has no outline would be an empty place. The next font can show it.
fn drop_colour_only(
    font: &FontRef,
    loca: &OldLoca,
    glyf: &OldGlyf,
    characters: &mut BTreeMap<char, GlyphId>,
) -> Result<(), Error> {
    const COLOURS: [Tag; 4] = [Tag::new(b"COLR"), Tag::new(b"CBDT"), Tag::new(b"sbix"), Tag::new(b"SVG ")];
    if COLOURS.iter().all(|table| font.data_for_tag(*table).is_none()) {
        return Ok(());
    }
    characters.retain(|character, glyph| {
        let is_empty = matches!(loca.get_glyf(*glyph, glyf), Ok(None));
        !is_empty || character.is_whitespace() || letters::is_unseen(*character)
    });
    if characters.is_empty() { Err(Error::NoCharacters) } else { Ok(()) }
}

/// The scripts and the features that a table has rules for.
fn tags(scripts: Result<ScriptList, ReadError>, features: Result<FeatureList, ReadError>) -> BTreeSet<Tag> {
    let scripts = scripts.iter().flat_map(|list| list.script_records()).map(|script| script.script_tag());
    let features = features.iter().flat_map(|list| list.feature_records()).map(|feature| feature.feature_tag());
    scripts.chain(features).collect()
}

/// The glyphs of these characters, all forms they can take, and the parts they are made of.
fn kept_glyphs(
    font: &FontRef,
    loca: &OldLoca,
    glyf: &OldGlyf,
    wanted: impl Iterator<Item = GlyphId>,
    count: u32,
) -> Result<IntSet<GlyphId>, Error> {
    let mut kept: IntSet<GlyphId> = wanted.chain([GlyphId::NOTDEF]).collect();
    if let Ok(gsub) = font.gsub() {
        closure::follow_rules(&gsub, &mut kept, count).map_err(damaged("GSUB"))?;
    }
    let mut open: Vec<GlyphId> = kept.iter().collect();
    while let Some(glyph) = open.pop() {
        if let Some(OldGlyph::Composite(whole)) = loca.get_glyf(glyph, glyf).map_err(damaged("glyf"))? {
            for part in whole.components().map(|part| part.glyph) {
                if part.to_u32() >= count {
                    return Err(Error::Damaged("glyf"));
                }
                if kept.insert(part) {
                    open.push(part);
                }
            }
        }
    }
    Ok(kept)
}

/// Every glyph keeps its number, because all rules use them. Those that are left out become empty, which costs almost
/// nothing. Also returns how many points or parts of each glyph a variation can move.
fn outlines(
    loca: &OldLoca,
    glyf: &OldGlyf,
    kept: &IntSet<GlyphId>,
    count: u32,
    sizes: &mut Sizes,
) -> Result<(Glyf, Loca, LocaFormat, Vec<usize>), Error> {
    let mut new = GlyfLocaBuilder::new();
    let mut movable = Vec::new();
    // Every point that somebody drew needs at least one byte. Points that repeat the last one do not.
    let mut points_left = glyf.offset_data().len();
    for glyph in (0..count).map(GlyphId::new) {
        let old = if kept.contains(glyph) { loca.get_glyf(glyph, glyf).map_err(damaged("glyf"))? } else { None };
        movable.push(match &old {
            Some(_) => {
                let size = sizes.of(glyph).ok_or(Error::Damaged("glyf"))?;
                points_left = points_left.checked_sub(size.own_points()).ok_or(Error::Damaged("glyf"))?;
                size.movable()
            }
            None => 0,
        });
        let mut outline: Glyph = old.map_or(Glyph::Empty, |old| old.to_owned_table());
        match &mut outline {
            Glyph::Simple(simple) => simple.instructions.clear(),
            Glyph::Composite(whole) => whole.set_instructions(&[]),
            Glyph::Empty => {}
        }
        new.add_glyph(&outline).map_err(|_| Error::Damaged("glyf"))?;
    }
    let (new_glyf, new_loca, format) = new.build();
    Ok((new_glyf, new_loca, format, movable))
}

/// Says that the font brings no code for hinting. A short table, which is only for PostScript outlines, gets longer.
fn without_code(maxp: &mut Maxp) {
    maxp.max_zones = Some(1);
    for field in [
        &mut maxp.max_twilight_points,
        &mut maxp.max_storage,
        &mut maxp.max_function_defs,
        &mut maxp.max_instruction_defs,
        &mut maxp.max_stack_elements,
        &mut maxp.max_size_of_instructions,
    ] {
        *field = Some(0);
    }
}

fn weights(font: &FontRef, own: u16) -> Result<std::ops::RangeInclusive<u16>, Error> {
    let axis = font.fvar().ok().and_then(|fvar| {
        let axis = fvar.axes().ok()?.iter().find(|axis| axis.axis_tag() == Tag::new(b"wght"))?;
        let weight = |value: f64| value.round().clamp(1.0, 1000.0) as u16;
        Some(weight(axis.min_value().to_f64())..=weight(axis.max_value().to_f64()))
    });
    match axis {
        Some(axis) if axis.is_empty() => Err(Error::Damaged("fvar")),
        Some(axis) => Ok(axis),
        // Some old fonts count from 1 to 9.
        None if (1..10).contains(&own) => Ok(own * 100..=own * 100),
        None => Ok(own.clamp(1, 1000)..=own.clamp(1, 1000)),
    }
}

/// Copyright, licence, and who made it stay, because most free licences ask for that. Each once, by its number.
fn texts(font: &FontRef) -> BTreeMap<u16, String> {
    const COPYRIGHT_TO_TRADEMARK: std::ops::RangeInclusive<u16> = 0..=7;
    let mut texts = BTreeMap::new();
    let Ok(name) = font.name() else { return texts };
    let axes = font.fvar().and_then(|fvar| fvar.axes()).unwrap_or_default();
    let axes: BTreeSet<u16> = axes.iter().map(|axis| axis.axis_name_id().to_u16()).collect();
    let mut left = MAX_TEXTS;
    for record in name.name_record().iter().filter(|record| record.is_unicode()) {
        let id = record.name_id().to_u16();
        let is_wanted =
            COPYRIGHT_TO_TRADEMARK.contains(&id) || matches!(id, 8 | 9 | 11..=14 | 16 | 17 | 25) || axes.contains(&id);
        if !is_wanted || texts.contains_key(&id) {
            continue;
        }
        if left == 0 {
            break;
        }
        left -= 1;
        if let Ok(text) = record.string(name.string_data()) {
            // The end of a line also separates words.
            let text = text.chars().take(MAX_TEXT).map(|one| if one.is_control() { ' ' } else { one });
            let text: String = text.collect();
            let text = text.trim();
            if !text.is_empty() {
                texts.entry(id).or_insert_with(|| text.to_owned());
            }
        }
    }
    texts
}

fn names(texts: &BTreeMap<u16, String>) -> Name {
    // For Windows, in Unicode, in English. Browsers do not care about the language.
    let record = |(id, text): (&u16, &String)| NameRecord::new(3, 1, 0x409, NameId::new(*id), text.clone().into());
    Name::new(texts.iter().map(record).collect())
}

fn family(texts: &BTreeMap<u16, String>) -> String {
    let known = [16, 1, 4].iter().find_map(|id| texts.get(id));
    let name: String = known.into_iter().flat_map(|name| name.chars()).filter(|one| !is_invisible(*one)).collect();
    let words: Vec<&str> = name.split_whitespace().collect();
    words.join(" ").chars().take(MAX_NAME).collect()
}

/// Characters that hide, or turn around the text that comes after them. The two that join and separate letters in
/// Persian and in Indian languages are fine.
fn is_invisible(character: char) -> bool {
    matches!(character, '\u{61c}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}')
        || matches!(character, '\u{ad}' | '\u{115f}' | '\u{1160}' | '\u{3164}' | '\u{feff}' | '\u{ffa0}')
        || matches!(character, '\u{34f}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{fe00}'..='\u{fe0f}')
        || matches!(character, '\u{fff0}'..='\u{fffb}' | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}')
        // Tags: a whole hidden alphabet.
        || matches!(character, '\u{e0000}'..='\u{e0fff}')
}
