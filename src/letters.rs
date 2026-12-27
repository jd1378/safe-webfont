//! What browsers look up in a font instead of the characters of a text.

use std::collections::BTreeSet;
use std::ops::RangeInclusive;

use write_fonts::read::types::Tag;

/// Browsers take these signs apart, because their parts stand on two sides of a letter. Without the parts, there would be
/// an empty box, or a sign on one side only. Each text is a sign, and then its parts.
const PARTS: &[&str] = &[
    // Bengali
    "\u{9cb}\u{9c7}\u{9be}",
    "\u{9cc}\u{9c7}\u{9d7}",
    // Oriya
    "\u{b48}\u{b47}\u{b56}",
    "\u{b4b}\u{b47}\u{b3e}",
    "\u{b4c}\u{b47}\u{b57}",
    // Tamil
    "\u{bca}\u{bc6}\u{bbe}",
    "\u{bcb}\u{bc7}\u{bbe}",
    "\u{bcc}\u{bc6}\u{bd7}",
    // Telugu
    "\u{c48}\u{c46}\u{c56}",
    // Kannada
    "\u{cc0}\u{cbf}\u{cd5}",
    "\u{cc7}\u{cc6}\u{cd5}",
    "\u{cc8}\u{cc6}\u{cd6}",
    "\u{cca}\u{cc6}\u{cc2}",
    "\u{ccb}\u{cc6}\u{cc2}\u{cd5}",
    // Malayalam
    "\u{d4a}\u{d46}\u{d3e}",
    "\u{d4b}\u{d47}\u{d3e}",
    "\u{d4c}\u{d46}\u{d57}",
    // Sinhala
    "\u{dda}\u{dd9}\u{dca}",
    "\u{ddc}\u{dd9}\u{dcf}",
    "\u{ddd}\u{dd9}\u{dcf}\u{dca}",
    "\u{dde}\u{dd9}\u{ddf}",
    // Thai
    "\u{e33}\u{e4d}\u{e32}",
    // Lao
    "\u{eb3}\u{ecd}\u{eb2}",
    // Tibetan
    "\u{f73}\u{f71}\u{f72}",
    "\u{f75}\u{f71}\u{f74}",
    "\u{f76}\u{fb2}\u{f80}",
    "\u{f78}\u{fb3}\u{f80}",
    "\u{f81}\u{f71}\u{f80}",
    // Khmer
    "\u{17be}\u{17c1}",
    "\u{17bf}\u{17c1}",
    "\u{17c0}\u{17c1}",
    "\u{17c4}\u{17c1}",
    "\u{17c5}\u{17c1}",
    // Balinese
    "\u{1b3b}\u{1b3a}\u{1b35}",
    "\u{1b3d}\u{1b3c}\u{1b35}",
    "\u{1b40}\u{1b3e}\u{1b35}",
    "\u{1b41}\u{1b3f}\u{1b35}",
    "\u{1b43}\u{1b42}\u{1b35}",
    // Chakma
    "\u{1112e}\u{11131}\u{11127}",
    "\u{1112f}\u{11132}\u{11127}",
    // Grantha
    "\u{1134b}\u{11347}\u{1133e}",
    "\u{1134c}\u{11347}\u{11357}",
    // Tulu-Tigalari
    "\u{113c5}\u{113c2}\u{113c2}",
    "\u{113c7}\u{113c2}\u{113b8}",
    "\u{113c8}\u{113c2}\u{113c9}",
    // Tirhuta
    "\u{114bb}\u{114b9}\u{114ba}",
    "\u{114bc}\u{114b9}\u{114b0}",
    "\u{114be}\u{114b9}\u{114bd}",
    // Siddham
    "\u{115ba}\u{115b8}\u{115af}",
    "\u{115bb}\u{115b9}\u{115af}",
    // Dives Akuru
    "\u{11938}\u{11935}\u{11930}",
];

/// In text from right to left, browsers look up the second of these instead of the first.
const MIRRORED: &[&str] = &[
    "()",
    ")(",
    "<>",
    "><",
    "[]",
    "][",
    "{}",
    "}{",
    "\u{ab}\u{bb}",
    "\u{bb}\u{ab}",
    "\u{2039}\u{203a}",
    "\u{203a}\u{2039}",
];

/// These characters, and those that browsers look up in their place.
pub fn looked_up(wanted: &BTreeSet<char>) -> BTreeSet<char> {
    let mut all = wanted.clone();
    for text in PARTS.iter().chain(MIRRORED) {
        let mut characters = text.chars();
        if characters.next().is_some_and(|first| wanted.contains(&first)) {
            all.extend(characters);
        }
    }
    all
}

/// Some fonts bring joined letters, or letters with their marks, as characters of their own instead of rules. Browsers use
/// them if there are no rules for the script. `gsub` and `gpos` are the scripts and features that there are rules for.
pub fn ready_forms(wanted: &BTreeSet<char>, gsub: &BTreeSet<Tag>, gpos: &BTreeSet<Tag>) -> Vec<RangeInclusive<char>> {
    let has = |table: &BTreeSet<Tag>, tag: &[u8; 4]| table.contains(&Tag::new(tag));
    let mut forms = Vec::new();
    let mut add = |letters: RangeInclusive<char>, has_rules: bool, ready: &[RangeInclusive<char>]| {
        if !has_rules && wanted.range(letters).next().is_some() {
            forms.extend_from_slice(ready);
        }
    };
    let joins = [b"isol", b"init", b"medi", b"fina"].iter().any(|feature| has(gsub, feature));
    add('\u{600}'..='\u{6ff}', joins, &['\u{fb50}'..='\u{fdff}', '\u{fe70}'..='\u{fefe}']);
    let places_marks = has(gpos, b"hebr") && has(gpos, b"mark");
    add('\u{5b0}'..='\u{5ea}', places_marks, std::slice::from_ref(&('\u{fb1d}'..='\u{fb4f}')));
    // Marks that move out of the way of tall letters: those of Windows, and those of the Macintosh.
    add('\u{e01}'..='\u{e5b}', has(gsub, b"thai"), &['\u{f700}'..='\u{f71a}', '\u{f880}'..='\u{f89e}']);
    forms
}

/// Characters that hide, join, turn text around, or select another form of the character before them.
pub fn is_unseen(character: char) -> bool {
    character.is_control()
        || matches!(character, '\u{ad}' | '\u{61c}' | '\u{feff}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}')
        || matches!(character, '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}')
        || matches!(character, '\u{fe00}'..='\u{fe0f}' | '\u{e0000}'..='\u{e0fff}')
}
