//! Small files that ask for more memory or time than there is, or bring something that harms who opens the result.
//!
//! Without its check, each of them ends the whole program, runs for minutes, or passes.

use std::time::{Duration, Instant};

use safe_webfont::{Error, Options, clean};
use write_fonts::FontBuilder;
use write_fonts::read::types::Tag;
use write_fonts::read::{FontRef, TableProvider};

const BLAKA: &[u8] = include_bytes!("fonts/blaka.ttf");

fn words(numbers: &[u16]) -> Vec<u8> {
    numbers.iter().flat_map(|number| number.to_be_bytes()).collect()
}

fn longs(numbers: impl IntoIterator<Item = u32>) -> Vec<u8> {
    numbers.into_iter().flat_map(u32::to_be_bytes).collect()
}

/// A real font with other tables.
fn with(tables: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut font = FontBuilder::new();
    for (tag, table) in tables {
        font.add_raw(Tag::new(tag), table.clone());
    }
    font.copy_missing_tables(FontRef::new(BLAKA).unwrap());
    font.build()
}

#[track_caller]
fn refuses(file: &[u8], error: Error) {
    let from = Instant::now();
    assert_eq!(clean(file, &Options::new()).map(|font| font.woff2.len()), Err(error));
    assert!(from.elapsed() < Duration::from_secs(10), "{:?}", from.elapsed());
}

/// A table of rules with this list of lookups, and nothing else.
fn rules(lookups: Vec<u8>) -> Vec<u8> {
    [words(&[1, 0, 10, 12, 14, 0, 0]), lookups].concat()
}

/// One lookup with as many offsets to the same subtable as fit.
fn shared(kind: u16, subtable: Vec<u8>) -> Vec<u8> {
    const COUNT: u16 = 20_000;
    let lookup = [words(&[kind, 0, COUNT]), words(&[6 + 2 * COUNT]).repeat(COUNT.into())].concat();
    rules([words(&[1, 4]), lookup, subtable].concat())
}

#[test]
fn rules_that_share_bytes_are_refused() {
    // Moves 10000 glyphs.
    let single = [words(&[1, 8, 4, 5]), words(&[1, 10_000]), (0..10_000u16).flat_map(u16::to_be_bytes).collect()];
    refuses(&with(&[(b"GPOS", shared(1, single.concat()))]), Error::Damaged("GPOS"));
}

#[test]
fn kinds_of_glyphs_that_overlap_are_refused() {
    let kinds = [words(&[2, 10_000]), words(&[0, 0xffff, 0]).repeat(10_000)].concat();
    let pairs = [words(&[2, 16, 0, 0, 22, 22, 1, 1]), words(&[1, 1, 1]), kinds].concat();
    let gpos = rules([words(&[1, 4, 2, 0, 1, 8]), pairs].concat());
    refuses(&with(&[(b"GPOS", gpos)]), Error::Damaged("GPOS"));
}

#[test]
fn conditions_that_contain_each_other_are_refused() {
    // "Not", and then the next condition, five bytes later.
    let conditions = [0, 5, 0, 0, 5].repeat(100_000);
    let variations = [words(&[1, 0]), longs([1, 16, 0]), words(&[1]), longs([6])].concat();
    let header = [words(&[1, 1, 14, 16, 18]), longs([20]), words(&[0, 0, 0])].concat();
    refuses(&with(&[(b"GSUB", [header, variations, conditions].concat())]), Error::Damaged("GSUB"));
}

/// Every glyph has the same twenty thousand rules, and all of them are the same long one.
#[test]
fn rules_that_take_hours_to_follow_are_refused() {
    const GLYPHS: u16 = 500;
    const RULES: u16 = 20_000;
    const LENGTH: u16 = 1000;
    let set_at = 6 + 2 * GLYPHS + 10;
    let context = [words(&[1, 6 + 2 * GLYPHS, GLYPHS]), words(&[set_at]).repeat(GLYPHS.into())].concat();
    let coverage = words(&[2, 1, 0, GLYPHS - 1, 0]);
    let set = [words(&[RULES]), words(&[2 + 2 * RULES]).repeat(RULES.into())].concat();
    let rule = [words(&[LENGTH, 0]), words(&[1]).repeat(usize::from(LENGTH) - 1)].concat();
    let lookup = [words(&[1, 4, 5, 0, 1, 8]), context, coverage, set, rule].concat();
    refuses(&with(&[(b"GSUB", rules(lookup))]), Error::Damaged("GSUB"));
}

#[test]
fn character_tables_without_end_are_refused() {
    let table = |records: u16, last: u32| {
        let record = [words(&[3, 10]), longs([4 + 8 * u32::from(records)])].concat();
        let groups = [words(&[12, 0]), longs([28, 0, 1, 0, last, 1])].concat();
        [words(&[0, records]), record.repeat(records.into()), groups].concat()
    };
    refuses(&with(&[(b"cmap", table(1, u32::MAX))]), Error::Damaged("cmap"));
    refuses(&with(&[(b"cmap", table(10_000, 0x10ffff))]), Error::Damaged("cmap"));
}

/// The offsets go forth and back, so every other glyph has the same bytes.
#[test]
fn glyphs_that_share_bytes_are_refused() {
    let font = FontRef::new(BLAKA).unwrap();
    let count = u32::from(font.maxp().unwrap().num_glyphs());
    let end = font.glyf().unwrap().offset_data().len() as u32;
    let mut head = font.table_data(Tag::new(b"head")).unwrap().as_bytes().to_vec();
    head[51] = 1;
    let loca = longs((0..=count).map(|glyph| if glyph % 2 == 0 { 0 } else { end }));
    refuses(&with(&[(b"head", head), (b"loca", loca)]), Error::Damaged("loca"));
}

/// Six levels, each with sixty times the one below, and at the end nothing to draw.
#[test]
fn glyphs_with_billions_of_empty_parts_are_refused() {
    const LEVELS: u16 = 6;
    let font = FontRef::new(BLAKA).unwrap();
    let count = u32::from(font.maxp().unwrap().num_glyphs());
    let glyph = |level: u16| {
        let part = |flags| words(&[flags, level + 1, 0]);
        [words(&[0xffff, 0, 0, 0, 0]), part(0x22).repeat(59), part(2)].concat()
    };
    let glyf: Vec<u8> = (0..LEVELS).flat_map(glyph).collect();
    let size = glyf.len() as u32 / u32::from(LEVELS);
    let loca = longs((0..=count).map(|glyph| size * glyph.min(LEVELS.into())));
    let mut head = font.table_data(Tag::new(b"head")).unwrap().as_bytes().to_vec();
    head[51] = 1;
    refuses(&with(&[(b"head", head), (b"loca", loca), (b"glyf", glyf)]), Error::Damaged("glyf"));
}

/// Our font with a weight, and these changes for every glyph that `has` them.
fn variable(offsets: impl Fn(u32, u32) -> u32, changes: &[u8]) -> Vec<u8> {
    let count = u32::from(FontRef::new(BLAKA).unwrap().maxp().unwrap().num_glyphs());
    let axis = [b"wght".to_vec(), longs([100 << 16, 400 << 16, 900 << 16]), words(&[0, 1])].concat();
    let fvar = [words(&[1, 0, 16, 2, 1, 20, 0, 8]), axis].concat();
    let data_at = 20 + 4 * (count + 1);
    let header = [words(&[1, 0, 1, 0]), longs([data_at]), words(&[count as u16, 1]), longs([data_at])].concat();
    let offsets = longs((0..=count).map(|glyph| offsets(glyph, changes.len() as u32)));
    with(&[(b"fvar", fvar), (b"gvar", [header, offsets, changes.to_vec()].concat())])
}

#[test]
fn changes_that_share_bytes_are_refused() {
    let changes = [words(&[0, 4]), vec![0; 8 << 20]].concat();
    let file = variable(|glyph, end| if glyph % 2 == 0 { 0 } else { end }, &changes);
    refuses(&file, Error::Damaged("gvar"));
}

#[test]
fn changes_of_points_that_do_not_exist_are_refused() {
    // One change with its own peak and points, for glyph 0. The four points for its size always exist.
    let glyph = |points: &[u8]| {
        let steps = [0x80 | (points[0] - 1)].repeat(2);
        let body = [points, &steps].concat();
        [words(&[1, 10, body.len() as u16, 0xa000, 0x4000]), body].concat()
    };
    let font = |changes: &[u8]| variable(|glyph, end| if glyph == 0 { 0 } else { end }, changes);
    clean(&font(&glyph(&[1, 0, 0])), &Options::new()).expect("a change of the first point is fine");

    let far = glyph(&[1, 0x80, 0x7f, 0xff]);
    let twice = glyph(&[2, 1, 0, 0]);
    let without_steps = [words(&[1, 10, 4, 0xa000, 0x4000]), vec![1, 0x80, 0x7f, 0xff]].concat();
    let with_more = [glyph(&[1, 0, 0]), b"what is this?".to_vec()].concat();
    let shared_that_is_missing = [words(&[1, 8, 0, 7]), vec![0; 4]].concat();
    for changes in [far, twice, without_steps, with_more, shared_that_is_missing] {
        refuses(&font(&changes), Error::Damaged("gvar"));
    }
}

/// A WOFF where all tables are the same bytes, without compression.
#[test]
fn packed_tables_that_share_bytes_are_refused() {
    const SIZE: u32 = 1 << 20;
    let file = |tables: u16| {
        let end = 44 + 20 * u32::from(tables);
        let mut file = [b"wOFF\0\x01\0\0".to_vec(), longs([end + SIZE]), words(&[tables, 0])].concat();
        file.resize(44, 0);
        for table in 0..u32::from(tables) {
            file.extend(longs([table, end, SIZE, SIZE, 0]));
        }
        file.resize((end + SIZE) as usize, 0);
        file
    };
    refuses(&file(90), Error::TooLarge);
    refuses(&file(60_000), Error::Damaged("table directory"));
}

#[test]
fn sizes_that_do_not_fit_together_are_refused() {
    let change = |tag: &[u8; 4], at: usize, number: u16| {
        let font = FontRef::new(BLAKA).unwrap();
        let mut table = font.table_data(Tag::new(tag)).unwrap().as_bytes().to_vec();
        table[at..at + 2].copy_from_slice(&number.to_be_bytes());
        with(&[(tag, table)])
    };
    refuses(&change(b"head", 18, 0), Error::Damaged("head"));
    refuses(&change(b"hhea", 34, 0xffff), Error::Damaged("hhea"));
    refuses(&change(b"hhea", 34, 0), Error::Damaged("hmtx"));
    refuses(&with(&[(b"hmtx", vec![0; 8])]), Error::Damaged("hmtx"));
}
