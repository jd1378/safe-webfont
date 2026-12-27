//! Reads the tables that browsers need, and writes them anew.

use std::collections::{BTreeMap, BTreeSet};

use write_fonts::from_obj::ToOwnedTable;
use write_fonts::read::collections::IntSet;
use write_fonts::read::tables::cmap::{CmapSubtable, PlatformId};
use write_fonts::read::tables::glyf::{Glyf as OldGlyf, Glyph as OldGlyph, SimpleGlyph};
use write_fonts::read::tables::loca::Loca as OldLoca;
use write_fonts::read::types::{GlyphId, NameId, Tag};
use write_fonts::read::{FontRef, ReadError, TableProvider, TopLevelTable};
use write_fonts::tables::cmap::Cmap;
use write_fonts::tables::glyf::{Glyf, GlyfLocaBuilder, Glyph};
use write_fonts::tables::loca::{Loca, LocaFormat};
use write_fonts::tables::name::{Name, NameRecord};
use write_fonts::tables::{
    avar::Avar, fvar::Fvar, gdef::Gdef, gpos::Gpos, gsub::Gsub, head::Head, hhea::Hhea, hmtx::Hmtx, hvar::Hvar,
    maxp::Maxp, mvar::Mvar, os2::Os2,
};
use write_fonts::validate::Validate;
use write_fonts::{FontBuilder, FontWrite};

use crate::{Error, Webfont, kerning, variations};

/// More than rich calligraphy needs. Absurd numbers here have broken readers of fonts.
const MAX_POINTS: usize = 5000;
const MAX_PARTS: usize = 60;

const MAX_NAME: usize = 100;
/// Licences can be long texts.
const MAX_TEXT: usize = 5000;

pub fn rebuild(file: &[u8], keep: Option<&BTreeSet<char>>) -> Result<Webfont, Error> {
    let font = FontRef::new(file).map_err(|_| Error::Damaged("table directory"))?;
    let glyf = font.glyf().map_err(damaged("glyf"))?;
    let loca = font.loca(None).map_err(damaged("loca"))?;
    let mut maxp: Maxp = font.maxp().map_err(damaged("maxp"))?.to_owned_table();

    let characters = characters(&font, keep, u32::from(maxp.num_glyphs))?;
    let kept = kept_glyphs(&font, &loca, &glyf, characters.values().copied(), u32::from(maxp.num_glyphs))?;
    let (new_glyf, new_loca, format, points) = outlines(&loca, &glyf, &kept, u32::from(maxp.num_glyphs))?;

    let mut head: Head = font.head().map_err(damaged("head"))?.to_owned_table();
    head.index_to_loc_format = i16::from(format == LocaFormat::Long);
    without_code(&mut maxp);
    let hhea: Hhea = font.hhea().map_err(damaged("hhea"))?.to_owned_table();
    let hmtx: Hmtx = font.hmtx().map_err(damaged("hmtx"))?.to_owned_table();
    let os2: Os2 = font.os2().map_err(damaged("OS/2"))?.to_owned_table();
    let cmap = Cmap::from_mappings(characters.iter().map(|(character, glyph)| (*character, *glyph)));
    let texts = texts(&font);

    let mut new = FontBuilder::new();
    add(&mut new, &head)?;
    add(&mut new, &hhea)?;
    add(&mut new, &hmtx)?;
    add(&mut new, &maxp)?;
    add(&mut new, &os2)?;
    add(&mut new, &cmap.map_err(|_| Error::Damaged("cmap"))?)?;
    add(&mut new, &names(&texts))?;
    add(&mut new, &new_glyf)?;
    add(&mut new, &new_loca)?;
    if let Some(post) = font.data_for_tag(Tag::new(b"post")).and_then(|post| post.as_bytes().get(4..32)) {
        // Version 3 is without the names of the glyphs.
        new.add_raw(Tag::new(b"post"), [&[0, 3, 0, 0], post].concat());
    }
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
    copy!(gdef: Gdef, gsub: Gsub, fvar: Fvar, avar: Avar, hvar: Hvar, mvar: Mvar);
    if font.data_for_tag(variations::TAG).is_some() {
        let gvar = font.gvar().map_err(damaged("gvar"))?;
        new.add_raw(variations::TAG, variations::rebuild(&gvar, &kept, &points).ok_or(Error::Damaged("gvar"))?);
    }

    let woff2 = ttf2woff2::encode(&new.build(), ttf2woff2::BrotliQuality::default());
    Ok(Webfont {
        woff2: woff2.map_err(|_| Error::Damaged("glyf"))?,
        name: family(&texts),
        weights: weights(&font, os2.us_weight_class)?,
        characters: characters.into_keys().collect(),
    })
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
    let mut all = BTreeMap::new();
    for record in cmap.encoding_records() {
        // Old fonts have a second table for the Macintosh, where the same numbers mean other characters.
        let is_unicode = match record.platform_id() {
            PlatformId::Unicode => true,
            PlatformId::Windows => matches!(record.encoding_id(), 1 | 10),
            _ => false,
        };
        let Ok(table) = record.subtable(cmap.offset_data()) else { continue };
        let pairs: Box<dyn Iterator<Item = (u32, GlyphId)>> = match &table {
            CmapSubtable::Format4(table) if is_unicode => Box::new(table.iter()),
            CmapSubtable::Format12(table) if is_unicode => Box::new(table.iter()),
            _ => continue,
        };
        for (code, glyph) in pairs {
            if let Some(character) = char::from_u32(code)
                && glyph != GlyphId::NOTDEF
                && glyph.to_u32() < count
            {
                all.entry(character).or_insert(glyph);
            }
        }
    }
    if let Some(keep) = keep {
        // Without rules for joining, browsers join Arabic letters with these ready forms, if the font has them.
        let is_arabic = |character: &char| ('\u{600}'..='\u{6ff}').contains(character);
        let joins_with_forms = font.gsub().is_err() && keep.iter().any(is_arabic);
        let is_form = |character| matches!(character, '\u{fb50}'..='\u{fdff}' | '\u{fe70}'..='\u{fefe}');
        all.retain(|character, _| keep.contains(character) || joins_with_forms && is_form(*character));
    }
    if all.is_empty() { Err(Error::NoCharacters) } else { Ok(all) }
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
        gsub.closure_glyphs_with_num_glyphs(&IntSet::all(), &mut kept, count).map_err(damaged("GSUB"))?;
    }
    let mut open: Vec<GlyphId> = kept.iter().collect();
    while let Some(glyph) = open.pop() {
        if let Some(OldGlyph::Composite(whole)) = loca.get_glyf(glyph, glyf).map_err(damaged("glyf"))? {
            open.extend(whole.components().map(|part| part.glyph).filter(|part| kept.insert(*part)));
        }
    }
    Ok(kept)
}

/// Every glyph keeps its number, because all rules use them. Those that are left out become empty, which costs almost
/// nothing. Also returns how many points or parts each glyph has.
fn outlines(
    loca: &OldLoca,
    glyf: &OldGlyf,
    kept: &IntSet<GlyphId>,
    count: u32,
) -> Result<(Glyf, Loca, LocaFormat, Vec<usize>), Error> {
    let mut new = GlyfLocaBuilder::new();
    let mut points = Vec::new();
    for glyph in (0..count).map(GlyphId::new) {
        let old = if kept.contains(glyph) { loca.get_glyf(glyph, glyf).map_err(damaged("glyf"))? } else { None };
        points.push(match &old {
            Some(OldGlyph::Simple(outline)) => count_points(outline).ok_or(Error::Damaged("glyf"))?,
            Some(OldGlyph::Composite(whole)) => match whole.components().take(MAX_PARTS + 1).count() {
                parts @ 0..=MAX_PARTS => parts,
                _ => return Err(Error::Damaged("glyf")),
            },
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
    Ok((new_glyf, new_loca, format, points))
}

/// Nothing if the contours do not follow each other, or a step between two points does not fit into the file.
fn count_points(outline: &SimpleGlyph) -> Option<usize> {
    let mut ends = outline.end_pts_of_contours().iter().map(|end| usize::from(end.get()) + 1);
    let count = ends.try_fold(0, |last, end| (end > last).then_some(end))?;
    if count > MAX_POINTS {
        return None;
    }
    let (mut x, mut y, mut known) = (0i16, 0i16, 0);
    for point in outline.points().take(count) {
        point.x.checked_sub(x).and(point.y.checked_sub(y))?;
        (x, y, known) = (point.x, point.y, known + 1);
    }
    (known == count).then_some(count)
}

/// Says that the font brings no code for hinting.
fn without_code(maxp: &mut Maxp) {
    maxp.max_zones = maxp.max_zones.map(|_| 1);
    for field in [
        &mut maxp.max_twilight_points,
        &mut maxp.max_storage,
        &mut maxp.max_function_defs,
        &mut maxp.max_instruction_defs,
        &mut maxp.max_stack_elements,
        &mut maxp.max_size_of_instructions,
    ] {
        *field = field.map(|_| 0);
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
    for record in name.name_record().iter().filter(|record| record.is_unicode()) {
        let id = record.name_id().to_u16();
        let is_wanted = COPYRIGHT_TO_TRADEMARK.contains(&id) || matches!(id, 8 | 9 | 11..=14 | 16 | 17 | 25);
        if let (true, Ok(text)) = (is_wanted, record.string(name.string_data())) {
            let text: String = text.chars().filter(|character| !character.is_control()).take(MAX_TEXT).collect();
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
    known.map(|name| name.chars().take(MAX_NAME).collect()).unwrap_or_default()
}
