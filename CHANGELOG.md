# Changelog

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [Semantic Versioning](https://semver.org/).

The bytes of a cleaned font are not part of what a version number promises: a new version of this crate, or of one it uses, can write the same font a little differently. A release may also refuse files that would do harm.

## [Unreleased]

Fonts that were refused, or came out wrong:

- Takes Nastaliq fonts such as Noto Nastaliq Urdu and Gulzar again, which 1.0.1 refused, and fonts with no list of lookups, with thousands of rules, with glyphs of many dots, with an empty first set of kerning pairs, or with pictures for the keys of a keyboard.
- Keeps the characters that browsers look up in place of the wanted ones, such as the parts of Thai and Tamil vowels, and the mirrored bracket for text from right to left.
- Keeps glyphs that are many rules away, the forms that variation selectors give, and ready joined forms if the font only has rules for other scripts.
- Takes the same glyph as browsers if the tables of characters contradict each other.
- Leaves out characters that have nothing but colours. They were empty places, and `Webfont::has` said that the font has them.
- `Webfont::has` no longer misses marks that nobody sees, such as U+200F and U+FE0F.
- Writes a font with only a space so that Chrome takes it, sets the bit in `head` that WOFF2 asks for, and keeps a space where a line ends in a licence.

## [1.0.1] - 2026-12-27

Please update: with 1.0.0, a small harmful file can still crash the program that cleans it, or keep it busy for half a minute.

- Refuses versions 1.2 of `GSUB` and `GPOS`, version 1.1 of the forms that depend on the weight, and version 2 of `avar` before anything in them is copied. They could ask for gigabytes of memory, or nest so deep that the program ended.
- Refuses rules in so many pieces that writing them takes very long.
- Refuses a list of changed points that some readers take for no points and others for all.
- Fixes marks at wrong places, or a font refused by its own reader, when a kind of marks has no mark in it.
- Writes WOFF2 with code of its own instead of the crate `ttf2woff2`, which leaves four crates fewer to trust. The files stay the same to the last byte.

## [1.0.0] - 2026-12-27

First version.

- Reads TTF, WOFF, and WOFF2 with TrueType outlines, also variable ones, and writes WOFF2.
- Keeps only the wanted characters, with their joined forms, ligatures, marks, and kerning.
- Leaves out hinting programs and every table that browsers do not need.
- Refuses damaged fonts, files that unpack to more than a limit, and files that ask for endless memory or time: tables that share bytes or overlap, glyphs and rules that contain each other, and glyphs that are absurdly large.
- Reads the changes between light and bold to the last byte, and refuses those of points that do not exist.
- Says the name, the weights, and the characters of the font.
- Is published from GitHub Actions, with signed attestations of where the file was built and what it depends on.
