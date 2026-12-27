//! Turns a font file that somebody uploaded into a small WOFF2 that is safe to hand to visitors.
//!
//! A font is a small program: it can carry code for hinting, and its tables have been used to take over devices. This
//! crate passes nothing on as it came. It reads every table that a browser needs with safe Rust, checks it, writes it
//! anew, and leaves out everything else. The same step makes the file small, because only the letters you ask for stay.
//!
//! ```no_run
//! use safe_webfont::{Options, clean};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let upload = std::fs::read("Vazirmatn[wght].ttf")?;
//! let options = Options::new().keep((' '..='~').chain("سلام دنیا".chars()));
//! let font = clean(&upload, &options)?;
//!
//! println!("{}: {} bytes, weights {:?}", font.name, font.woff2.len(), font.weights);
//! std::fs::write("vazirmatn.woff2", &font.woff2)?;
//! # Ok(())
//! # }
//! ```
//!
//! It takes TTF, WOFF, and WOFF2 with TrueType outlines, also variable ones. See the README for what is left out.
//!
//! One font takes between 0.03 and 1.3 seconds of computing in a release build. In an async server, call it where
//! blocking is allowed, such as `tokio::task::spawn_blocking`. That also turns a panic, which would be a mistake of
//! ours, into an error.
//!
//! Nothing can stop it halfway, so a hostile file can take some seconds. If strangers upload many files, run it in a
//! process of its own, with limits for memory and time.

mod bytes;
mod closure;
mod kerning;
mod layout;
mod letters;
mod pack;
mod rebuild;
mod sequences;
mod sizes;
mod unpack;
mod variations;

use std::collections::BTreeSet;
use std::fmt;
use std::ops::RangeInclusive;

/// What to keep, and how large a file may be.
#[derive(Debug, Clone)]
pub struct Options {
    keep: Option<BTreeSet<char>>,
    max_unpacked: usize,
}

impl Default for Options {
    fn default() -> Self {
        Self { keep: None, max_unpacked: 16 * 1024 * 1024 }
    }
}

impl Options {
    /// Keeps every letter, and reads fonts of up to 16 MiB unpacked.
    pub fn new() -> Self {
        Self::default()
    }

    /// Only these characters stay, with every form they take beside each other. Those the font does not have are no error.
    /// A second call adds to the first.
    ///
    /// Characters that browsers show in place of these stay too: the parts of signs that stand on two sides of a letter,
    /// and the other one of two brackets, for text from right to left. A letter with an accent, such as "é", is a
    /// character of its own. If texts can also have "e" and then the accent, keep all three.
    pub fn keep(mut self, characters: impl IntoIterator<Item = char>) -> Self {
        self.keep.get_or_insert_default().extend(characters);
        self
    }

    /// The most bytes of the font without compression, and of the file. A small WOFF can promise gigabytes. This is not a
    /// limit of memory: a hostile font can take some hundred megabytes, about ten times this number.
    pub fn max_unpacked(mut self, bytes: usize) -> Self {
        self.max_unpacked = bytes;
        self
    }
}

/// A font that is ready for a website.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Webfont {
    /// The file to serve, as `font/woff2`.
    pub woff2: Vec<u8>,
    /// The name of the family that the font gives itself, for people. At most 100 characters, without those that hide or
    /// turn text around. It can be empty. It is text of whoever made the file: escape it like any other.
    pub name: String,
    /// The lightest and the boldest it can be, from 1 to 1000. For a font that is not variable, both are its own weight.
    pub weights: RangeInclusive<u16>,
    /// The characters it can show.
    pub characters: BTreeSet<char>,
}

impl Webfont {
    /// Whether it can show all of this text. Characters it lacks come from the next font in `font-family`. Those that
    /// nobody sees, such as the end of a line or the sign that separates Persian letters, are never missing.
    pub fn has(&self, text: &str) -> bool {
        // Those that hide, join, turn text around, or select another form of the character before them.
        let is_unseen = |character: char| {
            character.is_control()
                || matches!(character, '\u{ad}' | '\u{61c}' | '\u{feff}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}')
                || matches!(character, '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}')
                || matches!(character, '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}')
        };
        text.chars().all(|character| is_unseen(character) || self.characters.contains(&character))
    }
}

/// Why a file is not usable. The text is short English for logs or people.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// Not a TTF, WOFF, or WOFF2 file.
    NotAFont,
    /// An OpenType font with PostScript outlines, usually an `.otf`. Most such fonts exist as TTF or WOFF2 too.
    PostScriptOutlines,
    /// Larger than [`Options::max_unpacked`].
    TooLarge,
    /// It has none of the characters to keep.
    NoCharacters,
    /// This part of the font is missing, or breaks the rules.
    Damaged(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAFont => f.write_str("not a TTF, WOFF, or WOFF2 font"),
            Self::PostScriptOutlines => {
                f.write_str("a font with PostScript outlines (OTF), only TrueType outlines work")
            }
            Self::TooLarge => f.write_str("the font is too large"),
            Self::NoCharacters => f.write_str("the font has none of the wanted characters"),
            Self::Damaged(part) => write!(f, "the font is damaged ({part})"),
        }
    }
}

impl std::error::Error for Error {}

/// Only the part that is used takes memory.
const STACK: usize = 256 << 20;

/// Reads a font and writes it anew.
pub fn clean(file: &[u8], options: &Options) -> Result<Webfont, Error> {
    let tables = unpack::unpack(file, options.max_unpacked)?;
    let rebuild = || rebuild::rebuild(&tables, options.keep.as_ref());
    if cfg!(target_family = "wasm") {
        return rebuild();
    }
    // `write-fonts` calls itself once for every table when it puts them into an order. If a stack is full, the whole
    // program ends, so it gets one that is large enough for all tables that `Budget` allows.
    std::thread::scope(|scope| {
        let thread = std::thread::Builder::new().stack_size(STACK).spawn_scoped(scope, rebuild);
        let result = thread.map_err(|_| Error::TooLarge)?.join();
        // It also has its own ways to give up on a font.
        result.unwrap_or(Err(Error::Damaged("rules between tables")))
    })
}

/// The example in the README has to work too.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
