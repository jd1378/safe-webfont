//! From WOFF and WOFF2 back to plain tables.

use std::io::{self, Read};

use crate::Error;

type Unpacked = Result<Vec<u8>, Box<dyn std::error::Error>>;

/// Returns the font as TTF.
pub fn unpack(file: &[u8], limit: usize) -> Result<Vec<u8>, Error> {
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
            read(&mut flate2::read::ZlibDecoder::new(packed), size)
        }),
        Some(b"wOF2") => wuff::decompress_woff2_with_custom_brotli(file, &mut |packed, size| {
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
