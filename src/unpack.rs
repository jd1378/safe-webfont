//! From WOFF and WOFF2 back to plain tables.

use std::io::{self, Read};

use crate::Error;
use crate::bytes::Table;

/// Fonts have about twenty. Some tables grow when they are unpacked, and each can grow again if it is there twice.
const MAX_TABLES: usize = 100;

type Unpacked = Result<Vec<u8>, Box<dyn std::error::Error>>;

/// Returns the font as TTF.
pub fn unpack(file: &[u8], limit: usize) -> Result<Vec<u8>, Error> {
    if file.len() > limit {
        return Err(Error::TooLarge);
    }
    if let Some(b"wOFF" | b"wOF2") = file.get(..4) {
        if file.get(4..8) == Some(b"ttcf") {
            return Err(Error::NotAFont);
        }
        if Table(file).size(12).is_none_or(|tables| tables > MAX_TABLES) {
            return Err(Error::Damaged("table directory"));
        }
    }
    if file.starts_with(b"wOFF") {
        let size = woff_size(Table(file)).ok_or(Error::Damaged("table directory"))?;
        if size > limit as u64 {
            return Err(Error::TooLarge);
        }
    }
    // The sizes in the file are only promises.
    let mut left = limit;
    let mut is_too_large = false;
    let mut read = |packed: &mut dyn Read, size: usize| -> Unpacked {
        let Some(rest) = left.checked_sub(size) else {
            is_too_large = true;
            return Err("too large".into());
        };
        left = rest;
        // One byte more shows that the promise was wrong.
        let mut bytes = Vec::new();
        packed.take(u64::try_from(size)? + 1).read_to_end(&mut bytes)?;
        if bytes.len() == size { Ok(bytes) } else { Err(io::Error::from(io::ErrorKind::InvalidData).into()) }
    };
    let unpacked = match file.get(..4) {
        Some([0, 1, 0, 0] | b"true") => Ok(file.to_vec()),
        Some(b"wOFF") => wuff::decompress_woff1_with_custom_z(file, &mut |packed, size| {
            inflate(packed, size).ok_or_else(|| "damaged".into())
        }),
        Some(b"wOF2") => wuff::decompress_woff2_with_custom_brotli(file, &mut |packed, size| {
            if has_large_window(packed) {
                return Err("not the Brotli of the web".into());
            }
            read(&mut brotli_decompressor::Decompressor::new(packed, 4096), size)
        }),
        Some(b"OTTO") => return Err(Error::PostScriptOutlines),
        _ => return Err(Error::NotAFont),
    };
    match unpacked {
        _ if is_too_large => Err(Error::TooLarge),
        Ok(font) if font.len() > limit => Err(Error::TooLarge),
        Ok(font) if font.starts_with(b"OTTO") => Err(Error::PostScriptOutlines),
        Ok(font) => Ok(font),
        Err(_) => Err(Error::Damaged("compression")),
    }
}

/// What the tables of a WOFF need together. Tables without compression can share their bytes, and each gets a copy.
fn woff_size(file: Table) -> Option<u64> {
    let mut sum = 0;
    for table in (0..file.size(12)?).map(|number| 44 + 20 * number) {
        let (packed, unpacked) = (file.u32(table + 8)?, file.u32(table + 12)?);
        if packed > unpacked {
            return None;
        }
        sum += u64::from(unpacked).next_multiple_of(4);
    }
    Some(sum)
}

/// These first bits ask for a gigabyte of memory. The Brotli of the web does not have them, but our reader takes them.
fn has_large_window(packed: &[u8]) -> bool {
    packed.first().is_some_and(|first| first & 0x7f == 0x11)
}

fn inflate(packed: &[u8], size: usize) -> Option<Vec<u8>> {
    const SLACK: u64 = 1 << 16;
    let mut reader = flate2::Decompress::new(true);
    // One byte more shows that the promise was wrong.
    let mut bytes = Vec::with_capacity(size + 1);
    for mut packed in packed.chunks(4096) {
        while !packed.is_empty() {
            let before = reader.total_in();
            let status = reader.decompress_vec(packed, &mut bytes, flate2::FlushDecompress::None).ok()?;
            if status == flate2::Status::StreamEnd {
                return (bytes.len() == size).then_some(bytes);
            }
            let read = usize::try_from(reader.total_in() - before).ok()?;
            if read == 0 {
                return None;
            }
            packed = &packed[read..];
        }
        // Blocks can be empty, and millions of them take long.
        if reader.total_out() + SLACK < reader.total_in() / 2 {
            return None;
        }
    }
    None
}
