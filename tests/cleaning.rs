//! What a cleaned font still does, and what it no longer has.

use std::collections::BTreeSet;
use std::panic::catch_unwind;
use std::time::{Duration, Instant};

use harfrust::{Buffer, Font, ShapeOptions, ShaperFont, shape};
use safe_webfont::{Error, Options, Webfont, clean};
use write_fonts::FontBuilder;
use write_fonts::read::tables::cmap::CmapSubtable;
use write_fonts::read::tables::glyf::{CurvePoint, Glyph};
use write_fonts::read::tables::head::Flags;
use write_fonts::read::types::{GlyphId, Tag};
use write_fonts::read::{FontRef, TableProvider};

/// Static, from an old tool. Its kerning has kinds of letters that no letter belongs to, and it has a second table of
/// characters for the Macintosh.
const SHABNAM: &[u8] = include_bytes!("fonts/shabnam.woff");
/// Variable, from light to bold.
const VAZIRMATN: &[u8] = include_bytes!("fonts/vazirmatn.woff2");
/// Plain tables, with code for hinting.
const BLAKA: &[u8] = include_bytes!("fonts/blaka.ttf");
const FONTS: [(&str, &[u8]); 3] = [("Shabnam", SHABNAM), ("Vazirmatn", VAZIRMATN), ("Blaka", BLAKA)];

/// Joined letters, marks above others, Latin pairs that move together, and an accent that the browser puts on.
const TEXTS: [&str; 5] = ["چلوکباب کوبیده با برنج", "مُحَمَّد لا الله خانهٔ", "۳۹۵٬۰۰۰ تومان؟", "AVATAR To Wa. fi", "é 0123"];

fn persian() -> Options {
    Options::new()
        .keep((' '..='~').chain('\u{a0}'..='\u{ff}').chain('\u{300}'..='\u{30c}').chain('\u{600}'..='\u{6ff}'))
}

fn plain(font: &[u8]) -> Vec<u8> {
    match &font[..4] {
        b"wOF2" => wuff::decompress_woff2_with_custom_brotli(font, &mut |packed, _| {
            let mut bytes = Vec::new();
            std::io::Read::read_to_end(&mut brotli_decompressor::Decompressor::new(packed, 4096), &mut bytes)?;
            Ok(bytes)
        })
        .unwrap(),
        b"wOFF" => wuff::decompress_woff1_with_custom_z(font, &mut |packed, _| {
            let mut bytes = Vec::new();
            std::io::Read::read_to_end(&mut flate2::read::ZlibDecoder::new(packed), &mut bytes)?;
            Ok(bytes)
        })
        .unwrap(),
        _ => font.to_vec(),
    }
}

fn cleaned(font: &[u8], options: &Options) -> (Webfont, Vec<u8>) {
    let font = clean(font, options).unwrap();
    let plain = plain(&font.woff2);
    (font, plain)
}

/// Which glyphs stand where.
fn places(font: &[u8], text: &str) -> Vec<(u32, i32, i32, i32)> {
    let font = Font::new(font.to_vec(), 0).unwrap();
    let mut buffer = Buffer::new();
    buffer.push_str(text);
    buffer.guess_segment_properties();
    shape(&ShaperFont::new(&font), &mut buffer, ShapeOptions::new()).unwrap();
    let places = buffer.glyph_positions().iter();
    buffer.glyph_infos().iter().zip(places).map(|(g, p)| (g.glyph_id, p.x_advance, p.x_offset, p.y_offset)).collect()
}

/// How the outline becomes bolder.
fn changes<'a>(font: &FontRef<'a>, glyph: u32) -> Option<&'a [u8]> {
    font.gvar().ok()?.data_for_gid(GlyphId::new(glyph)).unwrap().map(|data| data.as_bytes())
}

fn outline(font: &FontRef, glyph: u32) -> (Vec<CurvePoint>, usize) {
    match font.loca(None).unwrap().get_glyf(GlyphId::new(glyph), &font.glyf().unwrap()).unwrap() {
        Some(Glyph::Simple(simple)) => (simple.points().collect(), 0),
        Some(Glyph::Composite(whole)) => (Vec::new(), whole.components().count()),
        None => (Vec::new(), 0),
    }
}

#[test]
fn text_looks_the_same_afterwards() {
    for (name, file) in FONTS {
        let (old, (_, new)) = (plain(file), cleaned(file, &persian()));
        let (old_font, new_font) = (FontRef::new(&old).unwrap(), FontRef::new(&new).unwrap());
        for text in TEXTS {
            let glyphs = places(&old, text);
            assert_eq!(glyphs, places(&new, text), "{name}: {text}");
            for (glyph, ..) in glyphs {
                assert_eq!(outline(&old_font, glyph), outline(&new_font, glyph), "{name}: {text}, glyph {glyph}");
                assert_eq!(changes(&old_font, glyph), changes(&new_font, glyph), "{name}: {text}, glyph {glyph}");
            }
        }
        let shared = |font: &FontRef| {
            let tuples = font.gvar().ok()?.shared_tuples().unwrap().tuples();
            Some(tuples.iter().map(|tuple| format!("{:?}", tuple.unwrap().values())).collect::<Vec<_>>())
        };
        assert_eq!(shared(&old_font), shared(&new_font), "{name}");
    }
}

#[test]
fn only_what_browsers_need_stays() {
    let known = [
        "GDEF", "GPOS", "GSUB", "HVAR", "MVAR", "OS/2", "avar", "cmap", "fvar", "gasp", "glyf", "gvar", "head", "hhea",
    ];
    let known: BTreeSet<_> = known.into_iter().chain(["hmtx", "loca", "maxp", "name", "post"]).collect();
    for (name, file) in FONTS {
        let (_, new) = cleaned(file, &persian());
        let new = FontRef::new(&new).unwrap();
        for table in new.table_directory().table_records() {
            assert!(known.contains(table.tag().to_string().as_str()), "{name} still has {}", table.tag());
        }
        assert_eq!(new.maxp().unwrap().max_size_of_instructions(), Some(0));
        // The specification of WOFF2 asks for this sign that the font is not the original.
        assert!(new.head().unwrap().flags().contains(Flags::LOSSLESS_TRANSFORMED_FONT_DATA), "{name}");
        let (loca, glyf) = (new.loca(None).unwrap(), new.glyf().unwrap());
        for glyph in 0..new.maxp().unwrap().num_glyphs() {
            let code = match loca.get_glyf(glyph.into(), &glyf).unwrap() {
                Some(Glyph::Simple(simple)) => simple.instructions().len(),
                Some(Glyph::Composite(whole)) => whole.instructions().map_or(0, <[u8]>::len),
                None => 0,
            };
            assert_eq!(code, 0, "{name}, glyph {glyph}");
        }
    }
    let has_code = |table: &[u8; 4]| FontRef::new(BLAKA).unwrap().table_data(Tag::new(table)).is_some();
    assert!(has_code(b"prep"), "otherwise this test shows nothing");
}

#[test]
fn only_the_wanted_letters_stay() {
    let (all, _) = cleaned(SHABNAM, &Options::new());
    let (few, plain) = cleaned(SHABNAM, &Options::new().keep("سلام".chars()).keep(['A', '漢']));
    assert_eq!(few.characters, "سلامA".chars().collect());
    assert!(few.has("سالم\u{200c}سلام\n"), "what nobody sees is not missing");
    assert!(few.has("\u{200f}سا\u{ad}لم\u{2069}\u{feff}A\u{fe0f}"), "and neither is what turns text around");
    assert!(few.has("سالم") && !few.has("سلام B") && all.has("سلام B"));
    assert!(few.woff2.len() * 2 < all.woff2.len(), "{} of {}", few.woff2.len(), all.woff2.len());

    // The numbers stay, so that the rules for joining still fit. The outlines of the others are gone.
    let new = FontRef::new(&plain).unwrap();
    let glyphs = u32::from(new.maxp().unwrap().num_glyphs());
    let drawn = (0..glyphs).filter(|glyph| outline(&new, *glyph) != (Vec::new(), 0)).count();
    assert!((5..60).contains(&drawn), "{drawn}");
    assert_eq!(clean(SHABNAM, &Options::new().keep(['漢'])), Err(Error::NoCharacters));
}

fn words(numbers: &[u16]) -> Vec<u8> {
    numbers.iter().flat_map(|number| number.to_be_bytes()).collect()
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

/// A table with one feature, which uses all these lookups. Every script has it.
fn rules(feature: &[u8; 4], lookups: &[Vec<u8>]) -> Vec<u8> {
    let count = lookups.len() as u16;
    let numbers: Vec<u16> = (0..count).collect();
    let scripts = [words(&[1]), b"DFLT".to_vec(), words(&[8, 4, 0, 0, 0xffff, 1, 0])].concat();
    let features = [words(&[1]), feature.to_vec(), words(&[8, 0, count]), words(&numbers)].concat();
    let mut offsets = Vec::new();
    let mut end = 2 + 2 * count;
    for lookup in lookups {
        offsets.push(end);
        end += lookup.len() as u16;
    }
    let at = [10, 10 + scripts.len() as u16, 10 + (scripts.len() + features.len()) as u16];
    [words(&[1, 0]), words(&at), scripts, features, words(&[count]), words(&offsets), lookups.concat()].concat()
}

/// A table of characters for one platform. Each has the glyph with its number.
fn characters(platform: u16, encoding: u16, letters: &[(char, u16)]) -> (Vec<u8>, Vec<u8>) {
    let long = |number: usize| (number as u32).to_be_bytes();
    let sorted: std::collections::BTreeMap<_, _> = letters.iter().copied().collect();
    let groups = sorted.iter().flat_map(|(letter, glyph)| {
        [long(*letter as usize), long(*letter as usize), long(usize::from(*glyph))].concat()
    });
    let length = long(16 + 12 * letters.len());
    let table = [&words(&[12, 0]), &length[..], &[0; 4], &long(letters.len()), &groups.collect::<Vec<_>>()].concat();
    (words(&[platform, encoding]), table)
}

fn cmap(tables: &[(Vec<u8>, Vec<u8>)]) -> Vec<u8> {
    let mut end = 4 + 8 * tables.len() as u32;
    let mut records = words(&[0, tables.len() as u16]);
    for (platform, table) in tables {
        records.extend(platform);
        records.extend(end.to_be_bytes());
        end += table.len() as u32;
    }
    tables.iter().fold(records, |all, (_, table)| [all, table.clone()].concat())
}

/// Browsers do not look for these characters themselves, but for others.
#[test]
fn characters_that_stand_for_others_bring_them() {
    let brackets = "سلام (دنیا";
    let (_, new) = cleaned(VAZIRMATN, &Options::new().keep(brackets.chars()));
    assert_eq!(places(&plain(VAZIRMATN), brackets), places(&new, brackets));

    // A Thai sign that is always written as two, and a Tamil one with a part on each side of its letter.
    let letters = [('น', 1), ('า', 2), ('ำ', 3), ('ํ', 4), ('க', 5), ('ா', 6), ('ெ', 7), ('ொ', 8)];
    // Signs only move in a font that has rules for their script.
    let mut gsub = rules(b"liga", &[]);
    gsub[12..16].copy_from_slice(b"taml");
    let font = with(&[(b"cmap", cmap(&[characters(3, 10, &letters)])), (b"GSUB", gsub)]);
    for (text, glyphs) in [("นำ", [1, 4, 2]), ("கொ", [7, 5, 6])] {
        let (font, new) = (&font, cleaned(&font, &Options::new().keep(text.chars())).1);
        let shown: Vec<u32> = places(font, text).iter().map(|place| place.0).collect();
        assert_eq!(shown, glyphs, "{text}");
        assert_eq!(places(font, text), places(&new, text), "{text}");
        for glyph in glyphs {
            let [old, new] = [font, &new].map(|font| outline(&FontRef::new(font).unwrap(), glyph));
            assert_eq!(old, new, "{text}, glyph {glyph}");
        }
    }
}

#[test]
fn characters_have_the_glyphs_that_browsers_would_take() {
    let shown = |tables: &[(Vec<u8>, Vec<u8>)], text: &str| {
        let font = with(&[(b"cmap", cmap(tables))]);
        let (_, new) = cleaned(&font, &Options::new());
        assert_eq!(places(&font, text), places(&new, text), "{text}");
        places(&new, text).iter().map(|place| place.0).collect::<Vec<_>>()
    };
    // The tables of old fonts can contradict each other. They stand in the order of their numbers.
    let tables = [(0, 3), (0, 4), (3, 1), (3, 10)];
    let table = |number: usize| characters(tables[number].0, tables[number].1, &[('A', number as u16 + 1)]);
    assert_eq!(shown(&[table(0), table(1), table(2), table(3)], "A"), [4]);
    assert_eq!(shown(&[table(0), table(1), table(2)], "A"), [2]);
    assert_eq!(shown(&[table(0), table(2)], "A"), [3]);

    // Pictures on the keys of a keyboard.
    let pictures = characters(3, 0, &[('\u{f041}', 5), ('\u{f0e9}', 6)]);
    assert_eq!(shown(&[pictures], "Aé\u{f041}"), [5, 6, 5]);
}

#[test]
fn characters_keep_the_forms_that_a_selector_gives_them() {
    // "A" and the next three letters look as usual with the first selector. With the second, "B" and "Z" have others.
    let [first, second] = [0xfe00_u32, 0xe0100].map(|selector| selector.to_be_bytes()[1..].to_vec());
    let long = |number: u32| number.to_be_bytes().to_vec();
    let usual = [long(1), vec![0, 0, b'A', 3]].concat();
    let special = [long(2), vec![0, 0, b'B', 0, 20, 0, 0, b'Z', 0, 21]].concat();
    let records = [first, long(32), long(0), second, long(0), long(32 + usual.len() as u32)].concat();
    let length = 32 + usual.len() + special.len();
    let selectors = [words(&[14]), long(length as u32), long(2), records, usual, special].concat();
    let letters: Vec<_> = ('A'..='Z').zip(1..).collect();
    let font = with(&[(b"cmap", cmap(&[(words(&[0, 5]), selectors), characters(3, 10, &letters)]))]);
    let old = FontRef::new(&font).unwrap();
    let text = "A\u{fe00}B\u{fe00}B\u{e0100}Z\u{e0100}C\u{e0100}";
    let glyphs = |font: &[u8]| places(font, text).iter().map(|place| place.0).collect::<Vec<_>>();
    assert!(glyphs(&font).contains(&20) && glyphs(&font).contains(&21), "otherwise this test shows nothing");

    let (all, new) = cleaned(&font, &Options::new());
    assert_eq!(places(&font, text), places(&new, text));
    let variant = |font: &FontRef, letter: char| {
        let cmap = font.cmap().unwrap();
        let mut tables = cmap.encoding_records().iter().map(|record| record.subtable(cmap.offset_data()).unwrap());
        tables.find_map(|table| match table {
            CmapSubtable::Format14(table) => Some(table.map_variant(letter, '\u{fe00}')),
            _ => None,
        })
    };
    for letter in 'A'..='F' {
        assert_eq!(variant(&old, letter), variant(&FontRef::new(&new).unwrap(), letter), "{letter}");
    }
    assert!(cleaned(&all.woff2, &Options::new()).0 == all);

    let (_, new) = cleaned(&font, &Options::new().keep(['B']));
    let new = FontRef::new(&new).unwrap();
    assert_eq!(outline(&old, 20), outline(&new, 20));
    assert_eq!(outline(&new, 21), (Vec::new(), 0), "nothing leads to this one");
}

/// Chrome says "glyf: zero-length table".
#[test]
fn a_font_with_only_a_space_is_not_empty() {
    let mut head = FontRef::new(BLAKA).unwrap().table_data(Tag::new(b"head")).unwrap().as_bytes().to_vec();
    head[51] = 0;
    let count = usize::from(FontRef::new(BLAKA).unwrap().maxp().unwrap().num_glyphs());
    let space = cmap(&[characters(3, 1, &[(' ', 1)])]);
    let font = with(&[(b"head", head), (b"loca", vec![0; 2 * count + 2]), (b"cmap", space)]);
    let (_, new) = cleaned(&font, &Options::new());
    assert!(!FontRef::new(&new).unwrap().glyf().unwrap().offset_data().is_empty());
}

#[test]
fn characters_that_only_have_colours_are_left_out() {
    let old = FontRef::new(BLAKA).unwrap();
    let empty = (1..).find(|glyph| outline(&old, *glyph) == (Vec::new(), 0)).unwrap() as u16;
    let table = cmap(&[characters(3, 10, &[(' ', empty), ('A', 1), ('😀', empty)])]);
    let coloured = with(&[(b"cmap", table.clone()), (b"COLR", words(&[0; 7]))]);
    assert_eq!(cleaned(&coloured, &Options::new()).0.characters, " A".chars().collect());
    assert_eq!(clean(&coloured, &Options::new().keep(['😀'])), Err(Error::NoCharacters));
    // Without colours, it is empty because somebody wanted that.
    assert!(cleaned(&with(&[(b"cmap", table)]), &Options::new()).0.has("😀"));
}

/// Old fonts have joined letters, and letters with marks, as characters. They can still have rules for other scripts.
#[test]
fn ready_forms_stay_if_there_are_no_rules_for_them() {
    let letters = ['ب', '\u{fe8f}', '\u{fe90}', '\u{fe91}', '\u{fe92}', 'ב', '\u{5bc}', '\u{fb31}'];
    let letters = letters.into_iter().chain(['ป', '\u{e35}', '\u{f702}', '\u{f892}']).zip(1..).collect::<Vec<_>>();
    let font = with(&[(b"cmap", cmap(&[characters(3, 10, &letters)])), (b"GSUB", rules(b"liga", &[]))]);
    let old = FontRef::new(&font).unwrap();
    for (text, glyphs) in [("ببب", &[3, 5, 4][..]), ("ב\u{5bc}", &[8]), ("ป\u{e35}", &[9, 11])] {
        let (_, new) = cleaned(&font, &Options::new().keep(text.chars()));
        let shown: Vec<u32> = places(&font, text).iter().map(|place| place.0).collect();
        assert_eq!(shown, glyphs, "{text}");
        assert_eq!(places(&font, text), places(&new, text), "{text}");
        for glyph in shown {
            assert_eq!(outline(&old, glyph), outline(&FontRef::new(&new).unwrap(), glyph), "{text}, glyph {glyph}");
        }
    }
}

/// Some tools leave the tables there when they have taken all rules out.
#[test]
fn tables_without_rules_are_fine() {
    let empty = words(&[1, 0, 0, 0, 0]);
    let font = with(&[(b"GSUB", empty.clone()), (b"GPOS", empty)]);
    let (_, new) = cleaned(&font, &Options::new());
    assert_eq!(places(&font, "To"), places(&new, "To"));
}

#[test]
fn letters_without_pairs_do_no_harm() {
    let font = FontRef::new(BLAKA).unwrap();
    let glyph = |letter: char| font.cmap().unwrap().map_codepoint(letter).unwrap().to_u32() as u16;
    assert!(glyph('A') < glyph('T'));
    // No pair for "A", and "To" moves together.
    let sets = [words(&[0]), words(&[1, glyph('o'), 0xff9c])].concat();
    let coverage = words(&[1, 2, glyph('A'), glyph('T')]);
    let pairs = [words(&[1, 14, 4, 0, 2, 22, 24]), coverage, sets].concat();
    let font = with(&[(b"GPOS", rules(b"kern", &[[words(&[2, 0, 1, 8]), pairs].concat()]))]);
    let (_, new) = cleaned(&font, &Options::new());
    assert_ne!(places(&font, "To"), places(BLAKA, "To"), "otherwise this test shows nothing");
    assert_eq!(places(&font, "To Ao"), places(&new, "To Ao"));
}

/// "A" becomes glyph 2, and after a "z" that one glyph 3, and so on. Fonts that count or grow work like this.
#[test]
fn letters_that_change_many_times_stay() {
    const STEPS: u16 = 25;
    let font = FontRef::new(BLAKA).unwrap();
    let glyph = |letter: char| font.cmap().unwrap().map_codepoint(letter).unwrap().to_u32() as u16;
    assert_eq!(glyph('A'), 1);
    let coverage = |glyph| words(&[1, 1, glyph]);
    let one_more = words(&[1, 0, 1, 8, 1, 6, 1, 2, 1, 1, STEPS, 0]);
    let from_a_list = [words(&[1, 0, 1, 8, 2, 6 + 2 * STEPS, STEPS]), words(&(2..=STEPS + 1).collect::<Vec<_>>())];
    let from_a_list = [from_a_list.concat(), words(&[2, 1, 1, STEPS, 0])].concat();
    for step in [one_more, from_a_list] {
        let after_z = |number| {
            let rule = [words(&[6, 0, 1, 8, 3, 1, 18, 1, 24, 0, 1, 0, 0]), coverage(glyph('z')), coverage(number)];
            rule.concat()
        };
        let lookups: Vec<_> = [step].into_iter().chain((1..=STEPS).map(after_z)).collect();
        let font = with(&[(b"GSUB", rules(b"calt", &lookups))]);
        let (_, new) = cleaned(&font, &Options::new().keep("zA".chars()));
        let last = places(&font, "zA")[1].0;
        assert_eq!((last, places(&new, "zA")[1].0), (u32::from(STEPS) + 1, last));
        assert_eq!(outline(&FontRef::new(&font).unwrap(), last), outline(&FontRef::new(&new).unwrap(), last));
    }
}

#[test]
fn a_font_says_who_made_it_and_how_bold_it_is() {
    let (shabnam, plain) = cleaned(SHABNAM, &persian());
    assert_eq!((shabnam.name.as_str(), shabnam.weights), ("Shabnam", 400..=400));
    assert_eq!(cleaned(VAZIRMATN, &persian()).0.weights, 400..=700);

    let new = FontRef::new(&plain).unwrap();
    let names = new.name().unwrap();
    let kept: BTreeSet<_> = names.name_record().iter().map(|record| record.name_id().to_u16()).collect();
    assert!(kept.contains(&0) && kept.contains(&13), "copyright and licence: {kept:?}");
}

#[test]
fn words_on_different_lines_stay_apart() {
    let text: Vec<u16> = "The first\nand the last".encode_utf16().collect();
    let record = words(&[0, 1, 18, 3, 1, 0x409, 13, 2 * text.len() as u16, 0]);
    let (_, new) = cleaned(&with(&[(b"name", [record, words(&text)].concat())]), &Options::new());
    let names = FontRef::new(&new).unwrap().name().unwrap();
    let licence = names.name_record()[0].string(names.string_data()).unwrap();
    assert_eq!(licence.to_string(), "The first and the last");
}

#[test]
fn cleaning_twice_changes_nothing() {
    for (name, file) in FONTS {
        let (once, _) = cleaned(file, &persian());
        let (twice, _) = cleaned(&once.woff2, &persian());
        assert!(once == twice, "{name}");
    }
}

#[test]
fn other_files_are_refused() {
    for file in [&b""[..], b"<svg onload=alert(1)>", b"\x89PNG\r\n\x1a\n", b"ttcf\0\x01\0\0"] {
        assert_eq!(clean(file, &Options::new()), Err(Error::NotAFont));
    }
    assert_eq!(clean(b"OTTO\0\x01", &Options::new()), Err(Error::PostScriptOutlines));
    assert_eq!(clean(BLAKA, &Options::new().max_unpacked(BLAKA.len() - 1)), Err(Error::TooLarge));
    assert_eq!(clean(VAZIRMATN, &Options::new().max_unpacked(60_000)), Err(Error::TooLarge));
    for (_, file) in FONTS {
        assert!(matches!(clean(&file[..file.len() / 2], &Options::new()), Err(Error::Damaged(_))));
    }
}

/// A font whose composed glyphs all have the part that `part` gives for their number.
fn with_parts(font: &[u8], part: impl Fn(u16) -> u16) -> Vec<u8> {
    let read = FontRef::new(font).unwrap();
    let (loca, count) = (read.loca(None).unwrap(), read.maxp().unwrap().num_glyphs());
    let glyf = read.table_directory().table_records().iter().find(|table| table.tag() == *b"glyf").unwrap().offset();
    let mut changed = font.to_vec();
    let mut found = 0;
    for glyph in 0..count {
        if outline(&read, glyph.into()).1 > 0 {
            // The part comes after the number of contours, the four edges, and the flags.
            let at = glyf as usize + loca.get_raw(glyph.into()).unwrap() as usize + 12;
            changed[at..at + 2].copy_from_slice(&part(glyph).to_be_bytes());
            found += 1;
        }
    }
    assert!(found > 1, "otherwise this test shows nothing");
    changed
}

#[test]
fn glyphs_without_end_are_refused() {
    let font = plain(SHABNAM);
    let read = FontRef::new(&font).unwrap();
    let composed: Vec<u16> =
        (0..read.maxp().unwrap().num_glyphs()).filter(|glyph| outline(&read, (*glyph).into()).1 > 0).collect();
    let next = |glyph| composed[(composed.iter().position(|one| *one == glyph).unwrap() + 1) % composed.len()];
    let simple = (0..).find(|glyph| !outline(&read, *glyph).0.is_empty()).unwrap() as u16;
    let last = *composed.last().unwrap();

    let itself = with_parts(&font, |glyph| glyph);
    let circle = with_parts(&font, next);
    let deep = with_parts(&font, |glyph| if glyph == last { simple } else { next(glyph) });
    for (name, font) in [("itself", itself), ("circle", circle), ("deep", deep)] {
        assert_eq!(clean(&font, &Options::new()).map(|_| ()), Err(Error::Damaged("glyf")), "{name}");
    }
    assert!(clean(&with_parts(&font, |_| simple), &Options::new()).is_ok());
}

/// Readers may set aside as much memory as the font announces.
#[test]
fn a_font_announces_the_size_of_its_glyphs_truthfully() {
    for (name, file) in FONTS {
        let mut lying = plain(file);
        let maxp = FontRef::new(&lying).unwrap();
        let maxp =
            maxp.table_directory().table_records().iter().find(|table| table.tag() == *b"maxp").unwrap().offset();
        // From the number of points to the contours of composed glyphs, and then their parts and depth.
        for number in [6, 8, 10, 12, 28, 30] {
            lying[maxp as usize + number..][..2].copy_from_slice(&[0, 1]);
        }
        let (_, new) = cleaned(&lying, &persian());
        let new = FontRef::new(&new).unwrap();
        let maxp = new.maxp().unwrap();
        let glyphs = (0..maxp.num_glyphs()).map(|glyph| outline(&new, glyph.into()));
        let (points, parts) =
            glyphs.fold((0, 0), |(points, parts), glyph| (points.max(glyph.0.len()), parts.max(glyph.1)));
        assert_eq!(maxp.max_points().map(usize::from), Some(points), "{name}");
        assert_eq!(maxp.max_component_elements().map(usize::from), Some(parts), "{name}");
        assert_eq!(maxp.max_component_depth().unwrap() > 0, parts > 0, "{name}");
        assert_eq!(maxp.max_composite_points().unwrap() > 0, parts > 0, "{name}");
    }
}

/// A WOFF with one table of zeros. `promised` is its size in the header.
fn zeros(size: usize, promised: u32) -> Vec<u8> {
    let mut packed = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    std::io::copy(&mut std::io::Read::take(std::io::repeat(0), size as u64), &mut packed).unwrap();
    let packed = packed.finish().unwrap();
    let length = packed.len() as u32;
    let mut file = b"wOFF\0\x01\0\0".to_vec();
    file.extend((44 + 20 + length).to_be_bytes());
    file.extend([0, 1, 0, 0]);
    file.extend((28 + promised).to_be_bytes());
    file.extend([0; 24]);
    file.extend(b"glyf");
    for number in [64, length, promised, 0] {
        file.extend(number.to_be_bytes());
    }
    file.extend(packed);
    file
}

#[test]
fn a_small_file_cannot_fill_the_memory() {
    const SIZE: usize = 100 << 20;
    let bomb = zeros(SIZE, SIZE as u32);
    assert!(bomb.len() < SIZE / 500);
    assert_eq!(clean(&bomb, &Options::new()), Err(Error::TooLarge));
    // This one promises little, and brings a lot.
    assert_eq!(clean(&zeros(SIZE, SIZE as u32 / 100), &Options::new()), Err(Error::Damaged("compression")));
}

/// Changes a few bytes of real fonts, again and again, in one table after the other. `ATTACK_SECONDS=60` looks longer.
#[test]
fn damaged_fonts_never_panic() {
    // `clean` turns a panic into an error. Here we want to see it.
    let panics = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let (seen, print) = (panics.clone(), std::panic::take_hook());
    std::panic::set_hook(Box::new(move |panic| {
        seen.lock().unwrap().push(panic.to_string());
        print(panic);
    }));
    let seconds = std::env::var("ATTACK_SECONDS").ok().and_then(|text| text.parse().ok()).unwrap_or(3);
    std::thread::scope(|scope| {
        for (name, file) in FONTS {
            scope.spawn(move || attack(name, &plain(file), seconds));
            scope.spawn(move || attack(name, file, seconds));
        }
    });
    assert_eq!(*panics.lock().unwrap(), Vec::<String>::new());
}

fn attack(name: &str, file: &[u8], seconds: u64) {
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    let mut random = move |below: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % below as u64) as usize
    };
    let mut places = vec![0..file.len().min(600), 0..file.len()];
    if let Ok(font) = FontRef::new(file) {
        let tables = font.table_directory().table_records().iter();
        // The start of a table says how to read the rest.
        places
            .extend(tables.map(|table| table.offset() as usize..(table.offset() + table.length().min(3000)) as usize));
    }
    let options = persian();
    let (until, mut tries, mut fine) = (Instant::now() + Duration::from_secs(seconds), 0, 0);
    while Instant::now() < until {
        let place = &places[tries % places.len()];
        let changes: Vec<(usize, u8)> = (0..=random(4))
            .map(|_| (place.start + random(place.len()), [0, 1, 0x7f, 0x80, 0xff, random(256) as u8][random(6)]))
            .collect();
        let mut damaged = file.to_vec();
        changes.iter().for_each(|(at, value)| damaged[*at] = *value);
        let from = Instant::now();
        let result = catch_unwind(|| clean(&damaged, &options));
        assert!(result.is_ok(), "{name}, {} bytes: {changes:?}", file.len());
        assert!(from.elapsed() < Duration::from_secs(20), "{name}, {} bytes: {changes:?}", file.len());
        fine += usize::from(matches!(result, Ok(Ok(_))));
        tries += 1;
    }
    println!("{name}, {} bytes: {tries} damaged, {fine} of them still usable", file.len());
}

/// The library that follows the rules skips some of them, and stops after some steps.
#[test]
fn forms_that_come_from_other_forms_stay() {
    let words = |numbers: &[u16]| numbers.iter().flat_map(|number| number.to_be_bytes()).collect::<Vec<u8>>();
    let old = FontRef::new(BLAKA).unwrap();
    let glyph = |character: char| old.cmap().unwrap().map_codepoint(character).unwrap().to_u32() as u16;
    let keeps = |lookups: Vec<u8>, characters: &str, mut glyphs: std::ops::RangeInclusive<u16>| {
        let mut font = write_fonts::FontBuilder::new();
        font.add_raw(Tag::new(b"GSUB"), [words(&[1, 0, 10, 12, 14, 0, 0]), lookups].concat());
        font.copy_missing_tables(old.clone());
        let (_, new) = cleaned(&font.build(), &Options::new().keep(characters.chars()));
        let new = FontRef::new(&new).unwrap();
        assert!(glyphs.all(|glyph| outline(&new, glyph.into()) == outline(&old, glyph.into())), "{characters}");
    };

    // Each of two neighbours becomes the next glyph.
    let first = glyph('b');
    assert_eq!(glyph('c'), first + 1);
    keeps([words(&[1, 4, 1, 0, 1, 8]), words(&[1, 6, 1, 2, 1, first, first + 1, 0])].concat(), "bc", first..=first + 2);

    // Forty rules, each for what the next one in the list makes.
    const STEPS: u16 = 40;
    let first = glyph('d');
    let offsets: Vec<u16> = (0..STEPS).map(|step| 2 + 2 * STEPS + 20 * step).collect();
    let rule = |step: u16| words(&[1, 0, 1, 8, 1, 6, 1, 1, 1, first + step]);
    let rules = [words(&[STEPS]), words(&offsets), (0..STEPS).rev().flat_map(rule).collect()].concat();
    keeps(rules, "d", first..=first + STEPS);
}
