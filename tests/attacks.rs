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
    // Moves 500 glyphs.
    let single = [words(&[1, 8, 4, 5]), words(&[1, 500]), (0..500u16).flat_map(u16::to_be_bytes).collect()];
    refuses(&with(&[(b"GPOS", shared(1, single.concat()))]), Error::Damaged("GPOS"));
}

#[test]
fn kinds_of_glyphs_that_overlap_are_refused() {
    let kinds = [words(&[2, 10_000]), words(&[0, 500, 0]).repeat(10_000)].concat();
    let pairs = [words(&[2, 16, 0, 0, 22, 22, 1, 1]), words(&[1, 1, 1]), kinds].concat();
    let gpos = rules([words(&[1, 4, 2, 0, 1, 8]), pairs].concat());
    refuses(&with(&[(b"GPOS", gpos)]), Error::Damaged("GPOS"));
}

/// Kablammo has thousands of rules for long ranges of glyphs. That is cheap, because each range is read by itself.
#[test]
fn many_rules_for_all_glyphs_are_fine() {
    // Twenty thousand times, each of 250 glyphs becomes the next one.
    let gsub = shared(1, words(&[1, 6, 1, 2, 1, 0, 249, 0]));
    let from = Instant::now();
    clean(&with(&[(b"GSUB", gsub)]), &Options::new()).expect("this is cheap");
    assert!(from.elapsed() < Duration::from_secs(10), "{:?}", from.elapsed());
}

#[test]
fn conditions_that_contain_each_other_are_refused() {
    // "Not", and then the next condition, five bytes later.
    let conditions = [0, 5, 0, 0, 5].repeat(100_000);
    let variations = [words(&[1, 0]), longs([1, 16, 0]), words(&[1]), longs([6])].concat();
    let header = [words(&[1, 1, 14, 16, 18]), longs([20]), words(&[0, 0, 0])].concat();
    refuses(&with(&[(b"GSUB", [header, variations, conditions].concat())]), Error::Damaged("GSUB"));
}

/// The libraries know newer versions of some tables, with more offsets. If nobody checks those, all limits are in vain.
#[test]
fn versions_that_are_not_checked_are_refused() {
    // All lists are empty.
    let newer = |minor: u16| [words(&[1, minor, 26, 26, 26]), vec![0; 20]].concat();
    clean(&with(&[(b"GSUB", newer(1)), (b"GPOS", newer(1))]), &Options::new()).expect("these are checked");
    refuses(&with(&[(b"GSUB", newer(2))]), Error::Damaged("GSUB"));
    refuses(&with(&[(b"GPOS", newer(2))]), Error::Damaged("GPOS"));

    // The same for forms that depend on the weight.
    let variations = |minor: u16| [words(&[1, 1, 22, 22, 22]), longs([14]), words(&[1, minor]), vec![0; 12]].concat();
    clean(&with(&[(b"GSUB", variations(0))]), &Options::new()).expect("this is checked");
    refuses(&with(&[(b"GSUB", variations(1))]), Error::Damaged("GSUB"));
    refuses(&with(&[(b"GPOS", variations(1))]), Error::Damaged("GPOS"));

    for version in [[1, 1], [2, 0]] {
        let avar = [words(&version), words(&[0, 1, 0]), vec![0; 8]].concat();
        let axis = [b"wght".to_vec(), longs([100 << 16, 400 << 16, 900 << 16]), words(&[0, 1])].concat();
        let fvar = [words(&[1, 0, 16, 2, 1, 20, 0, 8]), axis].concat();
        refuses(&with(&[(b"fvar", fvar), (b"avar", avar)]), Error::Damaged("avar"));
    }
}

/// One of everything, and each names the others by these numbers.
struct Numbers {
    feature: u16,
    required_feature: u16,
    lookup: u16,
    mark_set: u16,
    called_glyph: u16,
    called_lookup: u16,
}

impl Numbers {
    const FINE: Self =
        Self { feature: 0, required_feature: 0xffff, lookup: 0, mark_set: 0, called_glyph: 0, called_lookup: 0 };

    /// `kind` is that of a rule for glyphs that stand beside each other.
    fn font(&self, tag: &[u8; 4], kind: u16) -> Vec<u8> {
        let scripts = [words(&[1]), b"DFLT".to_vec(), words(&[8, 4, 0, 0, self.required_feature, 1, self.feature])];
        let features = [words(&[1]), b"test".to_vec(), words(&[8, 0, 1, self.lookup])];
        let lookups = words(&[1, 4, kind, 0x10, 1, 10, self.mark_set]);
        let rule = words(&[3, 1, 1, 12, self.called_glyph, self.called_lookup, 1, 1, 5]);
        let table = [words(&[1, 0, 10, 30, 44]), scripts.concat(), features.concat(), lookups, rule].concat();
        // One set of marks.
        let gdef = [words(&[1, 2, 0, 0, 0, 0, 14, 1, 1]), longs([8]), words(&[1, 1, 5])].concat();
        let none = rules(words(&[0]));
        with(&[(b"GSUB", none.clone()), (b"GPOS", none), (tag, table), (b"GDEF", gdef)])
    }
}

#[test]
fn numbers_of_what_does_not_exist_are_refused() {
    for (tag, name, kind) in [(b"GSUB", "GSUB", 5), (b"GPOS", "GPOS", 7)] {
        clean(&Numbers::FINE.font(tag, kind), &Options::new()).expect("all of these exist");
        clean(&Numbers { required_feature: 0, ..Numbers::FINE }.font(tag, kind), &Options::new()).expect("this too");
        for numbers in [
            Numbers { feature: 1, ..Numbers::FINE },
            Numbers { required_feature: 1, ..Numbers::FINE },
            Numbers { lookup: 1, ..Numbers::FINE },
            Numbers { mark_set: 1, ..Numbers::FINE },
            Numbers { called_glyph: 1, ..Numbers::FINE },
            Numbers { called_lookup: 1, ..Numbers::FINE },
        ] {
            refuses(&numbers.font(tag, kind), Error::Damaged(name));
        }
    }
}

/// The place of a glyph in the coverage says where its entry is.
#[test]
fn glyphs_without_an_entry_are_refused() {
    // Glyph 5 becomes 6, and glyph 7 has no entry. And the same for rules that go backwards.
    let one = |glyphs: u16| words(&[1, 4, 1, 0, 1, 8, 2, 8, 1, 6, 1, glyphs, 5, 7]);
    let backwards = |glyphs: u16| words(&[1, 4, 8, 0, 1, 8, 1, 12, 0, 0, 1, 6, 1, glyphs, 5, 7]);
    // Glyph 5 becomes glyphs 6 and 6.
    let more = |glyphs: u16| words(&[1, 4, 2, 0, 1, 8, 1, 14, 1, 8, 2, 6, 6, 1, glyphs, 5, 7]);
    for lookup in [&one as &dyn Fn(u16) -> Vec<u8>, &backwards, &more] {
        clean(&with(&[(b"GSUB", rules(lookup(1)))]), &Options::new()).expect("every glyph has an entry");
        refuses(&with(&[(b"GSUB", rules(lookup(2)))]), Error::Damaged("GSUB"));
        refuses(&with(&[(b"GSUB", rules(lookup(0)))]), Error::Damaged("GSUB"));
    }
}

/// Whoever sets aside a place for every glyph would write behind it.
#[test]
fn rules_for_glyphs_that_do_not_exist_are_refused() {
    let count = FontRef::new(BLAKA).unwrap().maxp().unwrap().num_glyphs();
    let single = |kind: u16, table: &[u16]| rules([words(&[1, 4, kind, 0, 1, 8]), words(table)].concat());
    // What is covered, in a list and in a range, what a glyph becomes, what has to stand beside it, and a kind.
    type Rule<'a> = (&'a [u8; 4], &'a dyn Fn(u16) -> Vec<u8>);
    let tables: [Rule; 11] = [
        (b"GSUB", &|glyph| single(1, &[1, 6, 0, 1, 2, 5, glyph])),
        (b"GSUB", &|glyph| single(1, &[1, 6, 0, 2, 1, 5, glyph, 0])),
        (b"GSUB", &|glyph| single(1, &[1, 6, glyph - 5, 1, 1, 5])),
        (b"GSUB", &|glyph| single(1, &[2, 8, 1, glyph, 1, 1, 5])),
        (b"GSUB", &|glyph| single(2, &[1, 14, 1, 8, 2, 6, glyph, 1, 1, 5])),
        (b"GSUB", &|glyph| single(4, &[1, 18, 1, 8, 1, 4, glyph, 2, 6, 1, 1, 5])),
        (b"GSUB", &|glyph| single(8, &[1, 12, 0, 0, 1, glyph, 1, 1, 5])),
        (b"GSUB", &|glyph| single(5, &[1, 18, 1, 8, 1, 4, 2, 0, glyph, 1, 1, 5])),
        (b"GSUB", &|glyph| single(6, &[1, 26, 1, 8, 1, 4, 1, 6, 2, 6, 1, glyph, 0, 1, 1, 5])),
        (b"GPOS", &|glyph| single(2, &[1, 18, 4, 0, 1, 12, 1, glyph, 9, 1, 1, 5])),
        (b"GDEF", &|glyph| words(&[1, 0, 12, 0, 0, 0, 1, glyph, 1, 1])),
    ];
    let none = rules(words(&[0]));
    for (number, (tag, table)) in tables.into_iter().enumerate() {
        let font = |glyph| {
            let font = with(&[(b"GSUB", none.clone()), (b"GPOS", none.clone()), (tag, table(glyph))]);
            clean(&font, &Options::new()).map(|_| number)
        };
        assert_eq!(font(count - 1), Ok(number));
        let part = ["GSUB", "GPOS", "GDEF"].into_iter().find(|part| part.as_bytes() == tag).unwrap();
        assert_eq!(font(count), Err(Error::Damaged(part)), "{number}");
    }
}

/// Thousands of subtables with thousands of tables each: none is large, but each moves all others.
#[test]
fn rules_that_take_minutes_to_write_are_refused() {
    const SUBTABLES: u16 = 3000;
    const GLYPHS: u16 = 40;
    // Each glyph becomes two others.
    let coverage = words(&[2, 1, 1, GLYPHS, 0]);
    let sequences_at = 6 + 2 * GLYPHS + 10;
    let offsets: Vec<u16> = (0..GLYPHS).map(|glyph| sequences_at + 6 * glyph).collect();
    let subtable =
        [words(&[1, 6 + 2 * GLYPHS, GLYPHS]), words(&offsets), coverage, words(&[2, 1, 2]).repeat(GLYPHS.into())];
    let subtable = subtable.concat();
    let mut lookup = [words(&[1, 4, 7, 0, SUBTABLES])].concat();
    let places = 6 + 2 * SUBTABLES;
    lookup.extend((0..SUBTABLES).flat_map(|number| (places + 8 * number).to_be_bytes()));
    for number in 0..u32::from(SUBTABLES) {
        let left = 8 * (u32::from(SUBTABLES) - number);
        lookup.extend([words(&[1, 2]), longs([left + number * subtable.len() as u32])].concat());
    }
    lookup.extend(subtable.repeat(SUBTABLES.into()));
    refuses(&with(&[(b"GSUB", rules(lookup))]), Error::Damaged("GSUB"));
}

/// Fonts for Nastaliq have thousands of rules that use the same few lists of glyphs again and again.
#[test]
fn rules_that_share_most_of_their_tables_are_fine() {
    const RULES: u16 = 2000;
    const LISTS: u16 = 20;
    // Each rule: ten glyphs that stand beside each other, and no change. The lists come after the last rule.
    const RULE: u16 = 6 + 2 * 10;
    let rule = |number: u16| {
        let list =
            |place: u16| RULE * (RULES - number) + 6 * ((number / LISTS.pow(u32::from(place % 3)) + place) % LISTS);
        [words(&[3, 10, 0]), words(&(0..10).map(list).collect::<Vec<_>>())].concat()
    };
    let offsets: Vec<u16> = (0..RULES).map(|number| 6 + 2 * RULES + 8 * number).collect();
    let extension = |number| {
        let left = 8 * (RULES - number) + RULE * number;
        words(&[1, 5, 0, left])
    };
    let lookup = [words(&[1, 4, 7, 0, RULES]), words(&offsets), (0..RULES).flat_map(extension).collect()].concat();
    let lists = (0..LISTS).flat_map(|glyph| words(&[1, 1, glyph + 1])).collect();
    let font = with(&[(b"GSUB", rules([lookup, (0..RULES).flat_map(rule).collect(), lists].concat()))]);
    clean(&font, &Options::new()).expect("there are few tables to write");
}

/// If a table of marks is too large, `write-fonts` makes one for each kind of mark, and each gets all the letters.
#[test]
fn marks_that_multiply_a_list_of_letters_are_refused() {
    const KINDS: u16 = 4000;
    const LETTERS: u16 = 32_750;
    const MOVED: u16 = 14_000;
    // Four subtables that share bytes here, but not when they are written, so nothing fits without new tables.
    let header = |number: u16| words(&[2, 2 * MOVED + 8 * (4 - number), 4, MOVED]);
    let distances =
        [(0..MOVED).flat_map(|number| (7 * (number % 4000)).to_be_bytes()).collect(), words(&[2, 1, 1, MOVED, 0])];
    let single = [words(&[1, 0, 4, 14, 22, 30, 38]), (0..4).flat_map(header).collect(), distances.concat()].concat();

    // One mark of each kind, and no place for any of them.
    let marks: Vec<u8> = (0..KINDS).flat_map(|kind| words(&[kind, 2 + 4 * KINDS])).collect();
    let marks = [words(&[KINDS]), marks, words(&[1, 5, 5])].concat();
    let letters = [words(&[1, LETTERS]), (0..LETTERS).flat_map(|letter| (2 * letter).to_be_bytes()).collect()].concat();
    let table =
        [words(&[1, 14, 24 + marks.len() as u16, KINDS, 24, 12, 0, 2, 1, 1, KINDS, 0]), marks, letters].concat();
    let extension = [words(&[9, 0, 1, 8, 1, 4]), longs([8]), table].concat();
    let lookups = [words(&[2, 6, 6 + single.len() as u16]), single, extension].concat();
    refuses(&with(&[(b"GPOS", rules(lookups))]), Error::Damaged("GPOS"));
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

/// Handjet draws letters with up to 90 dots, and each dot can become a star with many points.
#[test]
fn glyphs_with_many_dots_are_fine() {
    const POINTS: u8 = 192;
    // One contour. Each point is one step to the right of the last, and one step above.
    let dot = [words(&[1, 0, 0, POINTS.into(), POINTS.into(), u16::from(POINTS) - 1, 0]), vec![0x37; POINTS.into()]];
    let dot = [dot.concat(), vec![1; 2 * usize::from(POINTS)]].concat();
    let part = |flags| words(&[flags, 0, 0]);
    let letter = [words(&[0xffff, 0, 0, 200, 200]), part(0x22).repeat(89), part(2)].concat();
    let count = u32::from(FontRef::new(BLAKA).unwrap().maxp().unwrap().num_glyphs());
    let ends = [0, dot.len() as u32, (dot.len() + letter.len()) as u32];
    let loca = longs((0..=count).map(|glyph| ends[glyph.min(2) as usize]));
    let mut head = FontRef::new(BLAKA).unwrap().table_data(Tag::new(b"head")).unwrap().as_bytes().to_vec();
    head[51] = 1;
    let font = with(&[(b"head", head), (b"loca", loca), (b"glyf", [dot, letter].concat())]);
    clean(&font, &Options::new()).expect("a computer draws this at once");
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

/// The best compression would take much longer than this. A font can be three times as large.
#[test]
fn large_fonts_do_not_take_long() {
    const POINTS: usize = 660;
    const GLYPHS: usize = 3300;
    let mut random = 1u32;
    let mut step = || {
        random ^= random << 13;
        random ^= random >> 17;
        random ^= random << 5;
        1 + (random & 1) as u8
    };
    let mut glyf = Vec::new();
    for _ in 0..GLYPHS {
        glyf.extend([words(&[1, 0, 0, 0, 0, POINTS as u16 - 1, 0]), vec![7; POINTS]].concat());
        glyf.extend((0..2 * POINTS).map(|_| step()));
        glyf.resize(glyf.len().next_multiple_of(4), 0);
    }
    let size = (glyf.len() / GLYPHS) as u32;
    let table = |tag: &[u8; 4], at: usize, number: u16| {
        let font = FontRef::new(BLAKA).unwrap();
        let mut table = font.table_data(Tag::new(tag)).unwrap().as_bytes().to_vec();
        table[at..at + 2].copy_from_slice(&number.to_be_bytes());
        table
    };
    let last = 0x20000 + GLYPHS as u32 - 2;
    let file = with(&[
        (b"head", table(b"head", 50, 1)),
        (b"maxp", table(b"maxp", 4, GLYPHS as u16)),
        (b"hhea", table(b"hhea", 34, GLYPHS as u16)),
        (b"hmtx", vec![0; 4 * GLYPHS]),
        (b"cmap", [words(&[0, 1, 3, 10]), longs([12]), words(&[12, 0]), longs([28, 0, 1, 0x20000, last, 1])].concat()),
        (b"loca", longs((0..=GLYPHS as u32).map(|glyph| size * glyph))),
        (b"glyf", glyf),
    ]);
    let from = Instant::now();
    clean(&file, &Options::new()).expect("only large");
    assert!(from.elapsed() < Duration::from_secs(20), "{:?}", from.elapsed());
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
    let none_or_all = [words(&[1, 10, 2, 0xa000, 0x4000]), vec![0x80, 0]].concat();
    let shared_that_is_missing = [words(&[1, 8, 0, 7]), vec![0; 4]].concat();
    let body = [1, 0, 0, 0x80, 0x80, 0];
    let more_between = [words(&[1, 22, 5, 0xa000, 0x4000]), b"what is this".to_vec(), body.to_vec()].concat();
    let unknown_flag = [words(&[1, 10, 5, 0xb000, 0x4000]), body.to_vec()].concat();
    let unknown_count_flag = [words(&[0x1001, 10, 5, 0xa000, 0x4000]), body.to_vec()].concat();
    for changes in [
        far,
        twice,
        without_steps,
        with_more,
        none_or_all,
        shared_that_is_missing,
        more_between,
        unknown_flag,
        unknown_count_flag,
    ] {
        refuses(&font(&changes), Error::Damaged("gvar"));
    }
}

#[test]
fn numbers_of_changes_that_do_not_exist_are_refused() {
    let axis = [b"wght".to_vec(), longs([100 << 16, 400 << 16, 900 << 16]), words(&[0, 1])].concat();
    let fvar = [words(&[1, 0, 16, 2, 1, 20, 0, 8]), axis].concat();
    let count = FontRef::new(BLAKA).unwrap().maxp().unwrap().num_glyphs();
    // One part with this many changes of one byte.
    let store = |changes: u16| {
        let region = words(&[1, 1, 0, 0x4000, 0x4000]);
        let header = [words(&[1]), longs([12]), words(&[1]), longs([22])].concat();
        [header, region, words(&[changes, 0, 1, 0]), vec![0; changes.into()]].concat()
    };
    let hvar = |changes: u16, map: Option<u16>| {
        let map_at = map.map_or(0, |_| 20 + store(changes).len() as u32);
        let map = map.map_or(Vec::new(), |entry| [vec![0, 0x17], words(&[1, entry])].concat());
        vec![(b"HVAR", [words(&[1, 0]), longs([20, map_at, 0, 0]), store(changes), map].concat())]
    };
    let mvar = |part: u16, number: u16| {
        let record = [b"xhgt".to_vec(), words(&[part, number])].concat();
        vec![(b"MVAR", [words(&[1, 0, 0, 8, 1, 20]), record, store(2)].concat())]
    };
    // The width of glyph 5, and a store in the other table.
    let gpos = |part: u16, number: u16| {
        let single = words(&[1, 4, 1, 0, 1, 8, 1, 8, 0x40, 14, 1, 1, 5, part, number, 0x8000]);
        let gdef = [words(&[1, 3, 0, 0, 0, 0, 0]), longs([18]), store(2)].concat();
        vec![(b"GPOS", rules(single)), (b"GDEF", gdef)]
    };
    let font = |mut tables: Vec<(&'static [u8; 4], Vec<u8>)>| {
        tables.extend([(b"fvar", fvar.clone()), (b"GSUB", rules(words(&[0])))]);
        if tables[0].0 != b"GPOS" {
            tables.push((b"GPOS", rules(words(&[0]))));
        }
        with(&tables)
    };
    for fine in [hvar(count, None), hvar(2, Some(1)), mvar(0, 1), mvar(0xffff, 0xffff), gpos(0, 1)] {
        clean(&font(fine), &Options::new()).expect("this change exists");
    }
    let empty_map = {
        let map_at = 20 + store(2).len() as u32;
        let table = [words(&[1, 0]), longs([20, map_at, 0, 0]), store(2), vec![0, 0x17, 0, 0]].concat();
        vec![(b"HVAR", table)]
    };
    for (missing, table) in [
        (empty_map, "HVAR"),
        (hvar(count - 1, None), "HVAR"),
        (hvar(2, Some(2)), "HVAR"),
        (hvar(2, Some(0x100)), "HVAR"),
        (mvar(0, 2), "MVAR"),
        (mvar(1, 0), "MVAR"),
        (gpos(0, 2), "GPOS"),
        (gpos(1, 0), "GPOS"),
    ] {
        refuses(&font(missing), Error::Damaged(table));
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
    refuses(&change(b"head", 12, 0), Error::Damaged("head"));
    refuses(&change(b"head", 36, 0x7fff), Error::Damaged("head"));
    refuses(&change(b"head", 42, 0x8000), Error::Damaged("head"));
    refuses(&change(b"hhea", 34, 0xffff), Error::Damaged("hhea"));
    refuses(&change(b"hhea", 34, 0), Error::Damaged("hmtx"));
    refuses(&with(&[(b"hmtx", vec![0; 8])]), Error::Damaged("hmtx"));
}

/// Browsers refuse such a font, so it must not come out as a usable one.
#[test]
fn glyphs_that_browsers_refuse_are_refused() {
    let font = FontRef::new(BLAKA).unwrap();
    let old = font.table_data(Tag::new(b"glyf")).unwrap().as_bytes();
    let start = font.loca(None).unwrap().get_raw(0).unwrap() as usize;
    let change = |at: usize, bytes: &[u8]| {
        let mut glyf = old.to_vec();
        glyf[start + at..][..bytes.len()].copy_from_slice(bytes);
        with(&[(b"glyf", glyf)])
    };
    let number = |at: usize| usize::from(u16::from_be_bytes([old[start + at], old[start + at + 1]]));
    // The box is behind the number of contours, and the flags are behind the ends of the contours and the code.
    let contours = number(0);
    let flags = 10 + 2 * contours + 2 + number(10 + 2 * contours);
    clean(&change(2, &old[start + 2..start + 4]), &Options::new()).expect("nothing has changed");
    refuses(&change(2, &[0x7f, 0xff]), Error::Damaged("glyf"));
    refuses(&change(8, &[0x80, 0]), Error::Damaged("glyf"));
    refuses(&change(flags, &[old[start + flags] | 0x80]), Error::Damaged("glyf"));
}

/// People read the name, so it must not say more than they see.
#[test]
fn hidden_characters_in_the_name_are_left_out() {
    // Isolates, marks for directions, variation selectors, notes between lines, and a word in tags.
    let hidden =
        "\u{202e}\u{2066}\u{200f}\u{61c}\u{34f}\u{180e}\u{fe0f}\u{fff9}\u{1d173}\u{e0068}\u{e0069}\u{e0100}\0\u{85}";
    let text: Vec<u16> = format!("My{hidden} نیم\u{200c}فاصله").encode_utf16().collect();
    let name = [words(&[0, 1, 18, 3, 1, 0x409, 1, 2 * text.len() as u16, 0]), words(&text)].concat();
    let font = clean(&with(&[(b"name", name)]), &Options::new()).unwrap();
    assert_eq!(font.name, "My نیم\u{200c}فاصله");
}

/// Two parts, of which the second hangs with a point on a point of the first.
#[test]
fn parts_that_hang_on_missing_points_are_refused() {
    let font = FontRef::new(BLAKA).unwrap();
    let count = font.maxp().unwrap().num_glyphs();
    let mut head = font.table_data(Tag::new(b"head")).unwrap().as_bytes().to_vec();
    head[51] = 1;
    // Glyph 0 is a triangle, glyph 1 has the two parts, and the others are empty.
    let triangle = [words(&[1, 0, 0, 100, 100, 2, 0]), vec![0x37, 0x37, 0x37, 0, 50, 50, 0, 100, 0, 0]].concat();
    let hang = |on: u8, own: u8| {
        let parts = [words(&[0x22, 0, 0]), words(&[0, 0]), vec![on, own]].concat();
        let glyf = [triangle.clone(), words(&[0xffff, 0, 0, 100, 100]), parts].concat();
        let end = glyf.len() as u32;
        let loca = longs((0..=count).map(|glyph| [0, triangle.len() as u32, end][usize::from(glyph.min(2))]));
        with(&[(b"head", head.clone()), (b"loca", loca), (b"glyf", glyf), (b"cmap", first_glyph_is_a())])
    };
    clean(&hang(2, 2), &Options::new()).expect("these points exist");
    refuses(&hang(3, 0), Error::Damaged("glyf"));
    refuses(&hang(0, 3), Error::Damaged("glyf"));
}

/// The letter A is glyph 1, and there are no others.
fn first_glyph_is_a() -> Vec<u8> {
    [words(&[0, 1, 3, 10]), longs([12]), words(&[12, 0]), longs([28, 0, 1, 0x41, 0x41, 1])].concat()
}

/// The short table is for PostScript outlines, and does not say how large the glyphs are.
#[test]
fn a_short_table_of_sizes_becomes_a_full_one() {
    let count = FontRef::new(BLAKA).unwrap().maxp().unwrap().num_glyphs();
    let font = clean(&with(&[(b"maxp", words(&[0, 0x5000, count]))]), &Options::new()).unwrap();
    let full = clean(BLAKA, &Options::new()).unwrap();
    assert!(font == full);
}

/// Of three kinds of marks, the one in the middle has no mark. The places for it have to go in every row.
#[test]
fn kinds_of_marks_without_marks_leave_no_gap() {
    use write_fonts::read::tables::gpos::{MarkBasePosFormat1, PositionLookup, PositionSubtables};
    // Marks 1 and 2 of kinds 0 and 2, and bases 3 and 4 with three places each. The number of a place is its distance.
    let anchor = |distance: u16| words(&[1, distance, 0]);
    let marks = [words(&[2, 0, 10, 2, 16]), anchor(1), anchor(2)].concat();
    let bases = [words(&[2]), words(&[14, 20, 26, 32, 38, 44]), (10..16).flat_map(anchor).collect()].concat();
    let header = words(&[1, 12, 20, 3, 28, 28 + marks.len() as u16]);
    let subtable = [header, words(&[1, 2, 1, 2]), words(&[1, 2, 3, 4]), marks, bases].concat();
    let font = clean(&with(&[(b"GPOS", rules([words(&[1, 4, 4, 0, 1, 8]), subtable].concat()))]), &Options::new());
    let font = wuff::decompress_woff2_with_custom_brotli(&font.unwrap().woff2, &mut |packed, _| {
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut brotli_decompressor::Decompressor::new(packed, 4096), &mut bytes)?;
        Ok(bytes)
    });
    let font = font.unwrap();
    let gpos = FontRef::new(&font).unwrap().gpos().unwrap();
    let lookup: PositionLookup = gpos.lookup_list().unwrap().lookups().get(0).unwrap();
    let PositionSubtables::MarkToBase(tables) = lookup.subtables().unwrap() else { panic!("another kind of rule") };
    let table: MarkBasePosFormat1 = match tables.get(0).unwrap() {
        write_fonts::read::tables::gpos::MarkBasePos::Format1(table) => table,
        _ => panic!("another format"),
    };
    let kinds: Vec<u16> = table.mark_array().unwrap().mark_records().iter().map(|mark| mark.mark_class()).collect();
    assert_eq!((table.mark_class_count(), kinds), (2, vec![0, 1]));
    let bases = table.base_array().unwrap();
    let rows = bases.base_records().iter().map(|row| {
        let anchors = row.unwrap().base_anchors(bases.offset_data()).iter().map(|anchor| match anchor {
            Some(Ok(anchor)) => anchor.x_coordinate(),
            _ => -1,
        });
        anchors.collect::<Vec<_>>()
    });
    assert_eq!(rows.collect::<Vec<_>>(), [[10, 12], [13, 15]]);
}

/// Many real fonts name a glyph twice in a list that only says which glyphs a rule is for.
#[test]
fn glyphs_that_are_twice_in_a_list_are_fine() {
    let context = |list: &[u16]| {
        let table = [words(&[3, 0, 1, 12, 0, 0]), words(list)].concat();
        with(&[(b"GSUB", rules([words(&[1, 4, 6, 0, 1, 8]), table].concat()))])
    };
    let takes = |list: &[u16]| clean(&context(list), &Options::new()).map(|_| ());
    assert_eq!(takes(&[1, 3, 5, 6, 6]), Ok(()));
    assert_eq!(takes(&[2, 2, 5, 7, 0, 7, 9, 3]), Ok(()));
    assert_eq!(takes(&[1, 2, 6, 5]), Err(Error::Damaged("GSUB")));
    assert_eq!(takes(&[2, 2, 5, 7, 0, 6, 9, 3]), Err(Error::Damaged("GSUB")));

    // Here the place in the list says what the glyph becomes.
    let single = |list: &[u16], new: &[u16]| {
        let table = [words(&[2, 6 + 2 * new.len() as u16, new.len() as u16]), words(new), words(list)].concat();
        with(&[(b"GSUB", rules([words(&[1, 4, 1, 0, 1, 8]), table].concat()))])
    };
    clean(&single(&[1, 2, 5, 6], &[7, 8]), &Options::new()).expect("this is right");
    refuses(&single(&[1, 2, 6, 6], &[7, 8]), Error::Damaged("GSUB"));
}

/// Noto Sans JP has such rules.
#[test]
fn distances_without_entries_are_fine() {
    let single = |format: u16, count: u16| {
        let table = words(&[2, 8, format, count, 1, 2, 5, 6]);
        with(&[(b"GPOS", rules([words(&[1, 4, 1, 0, 1, 8]), table].concat()))])
    };
    clean(&single(0, 0), &Options::new()).expect("this changes nothing");
    refuses(&single(0, 1), Error::Damaged("GPOS"));
}
