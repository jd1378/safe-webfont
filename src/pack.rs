//! Writes a font as [WOFF2](https://www.w3.org/TR/WOFF2/).

use std::io;

use brotli::enc::BrotliEncoderParams;
use brotli::enc::backward_references::BrotliEncoderMode;
use write_fonts::read::types::Tag;
use write_fonts::read::{FontRef, TableProvider};

/// The tables that we write have short names in the format. The others are spelled out.
const SHORT_NAMES: [(&[u8; 4], u8); 17] = [
    (b"cmap", 0),
    (b"head", 1),
    (b"hhea", 2),
    (b"hmtx", 3),
    (b"maxp", 4),
    (b"name", 5),
    (b"OS/2", 6),
    (b"post", 7),
    (b"glyf", 10),
    (b"loca", 11),
    (b"gasp", 17),
    (b"GDEF", 26),
    (b"GPOS", 27),
    (b"GSUB", 28),
    (b"avar", 39),
    (b"fvar", 47),
    (b"gvar", 48),
];
const NO_SHORT_NAME: u8 = 63;
/// The format can also take outlines apart to make them smaller. We leave them as they are.
const OUTLINES_AS_THEY_ARE: u8 = 3 << 6;
/// The best compression takes up to three seconds for each megabyte, and a hostile font can have many. Few fonts
/// are larger than this, most of them for East Asia.
const MAX_FOR_BEST: usize = 4 << 20;

pub fn pack(font: &FontRef) -> io::Result<Vec<u8>> {
    const HEADER: usize = 48;
    const GLYF: Tag = Tag::new(b"glyf");
    const LOCA: Tag = Tag::new(b"loca");
    let tables = font.table_directory().table_records().iter();
    let mut tables: Vec<_> = tables.filter_map(|table| Some((table.tag(), font.data_for_tag(table.tag())?))).collect();
    // The format wants `loca` right behind `glyf`.
    tables.sort_by_key(|(tag, _)| if *tag == LOCA { (GLYF, 1) } else { (*tag, 0) });

    let (mut directory, mut all) = (Vec::new(), Vec::new());
    let mut unpacked = 12 + 16 * tables.len();
    for (tag, table) in &tables {
        let short = SHORT_NAMES.iter().find(|(name, _)| *tag == **name).map_or(NO_SHORT_NAME, |(_, number)| *number);
        directory.push(if matches!(*tag, GLYF | LOCA) { short | OUTLINES_AS_THEY_ARE } else { short });
        if short == NO_SHORT_NAME {
            directory.extend(tag.to_be_bytes());
        }
        directory.extend(base128(size(table.len())?));
        unpacked += table.len().next_multiple_of(4);
        all.extend(table.as_bytes());
    }

    let mut packed = Vec::new();
    let options = BrotliEncoderParams {
        quality: if all.len() > MAX_FOR_BEST { 9 } else { 11 },
        mode: BrotliEncoderMode::BROTLI_MODE_FONT,
        size_hint: all.len(),
        ..Default::default()
    };
    brotli::BrotliCompress(&mut all.as_slice(), &mut packed, &options)?;

    let length = (HEADER + directory.len() + packed.len()).next_multiple_of(4);
    let mut file = b"wOF2\0\x01\0\0".to_vec();
    file.extend(size(length)?.to_be_bytes());
    file.extend((size(tables.len())? << 16).to_be_bytes());
    file.extend(size(unpacked)?.to_be_bytes());
    file.extend(size(packed.len())?.to_be_bytes());
    // The version that the font gives itself.
    let head = tables.iter().find(|(tag, _)| *tag == *b"head").and_then(|(_, head)| head.as_bytes().get(4..8));
    file.extend(head.unwrap_or(&[0; 4]));
    // Without the two blocks for notes.
    file.resize(HEADER, 0);
    file.extend(directory);
    file.extend(packed);
    file.resize(length, 0);
    Ok(file)
}

fn size(number: usize) -> io::Result<u32> {
    u32::try_from(number).map_err(io::Error::other)
}

/// Seven bits in each byte, the highest first. All bytes but the last have the eighth bit.
fn base128(number: u32) -> impl Iterator<Item = u8> {
    let bytes = (32 - number.leading_zeros()).div_ceil(7).max(1);
    (0..bytes).rev().map(move |byte| (number >> (7 * byte)) as u8 & 0x7f | if byte > 0 { 0x80 } else { 0 })
}

#[cfg(test)]
mod tests {
    use super::base128;

    #[test]
    fn numbers_have_as_few_bytes_as_they_need() {
        for (number, bytes) in [
            (0, &[0][..]),
            (0x7f, &[0x7f]),
            (0x80, &[0x81, 0]),
            (0x3fff, &[0xff, 0x7f]),
            (0x4000, &[0x81, 0x80, 0]),
            (u32::MAX, &[0x8f, 0xff, 0xff, 0xff, 0x7f]),
        ] {
            assert_eq!(base128(number).collect::<Vec<_>>(), bytes, "{number}");
        }
    }
}
