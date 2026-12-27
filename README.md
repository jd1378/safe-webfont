# safe-webfont

Turns a font file that somebody uploaded into a small WOFF2 that is safe to hand to visitors.

It is for you if people can choose a font for their pages on your site: shops, profiles, documents, invitations. A font is more than drawings. It can carry programs for hinting, and its tables have been used to take over the devices that open them. It is also often ten times larger than the page around it. This crate does both jobs in one step:

- **Nothing is passed on as it came.** Every table that a browser needs is read, checked, and written anew, by code without `unsafe` in this crate. Everything else is left out.
- **Only the letters you ask for stay,** with all the forms they take beside each other. Arabic and Persian text still joins, and kerning still works.
- **Text looks the same.** Outlines, distances, and the change from light to bold are not touched.
- **Refused files do no harm.** A font that breaks the rules gives an error. So does a small file that asks for gigabytes or for hours, such as a glyph that contains itself, or thousands of rules that share the same bytes.

## Install

```sh
cargo add safe-webfont
```

It needs Rust 1.88 or newer.

## Example

```rust,no_run
use safe_webfont::{Options, clean};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let upload = std::fs::read("Vazirmatn[wght].ttf")?;
    let options = Options::new()
        .keep(' '..='~')
        .keep('\u{600}'..='\u{6ff}')
        .max_unpacked(8 * 1024 * 1024);
    let font = clean(&upload, &options)?;

    println!("{}: {} bytes, weights {:?}", font.name, font.woff2.len(), font.weights);
    if !font.has("سلام") {
        println!("Persian text will come from the next font in font-family");
    }
    std::fs::write("vazirmatn.woff2", &font.woff2)?;
    Ok(())
}
```

Without `keep`, every letter stays. The result also says what a `@font-face` rule needs:

```css
@font-face {
  font-family: Own;
  src: url(/fonts/vazirmatn.woff2) format("woff2");
  font-weight: 100 900; /* font.weights */
  font-display: swap;
}
```

From the command line: `cargo run --release --example clean -- in.ttf out.woff2 "letters to keep"`.

## What it takes

| File | |
|---|---|
| TTF, WOFF, WOFF2 with TrueType outlines | yes, also variable ones |
| OTF, or WOFF with PostScript outlines (`CFF`) | no, `Error::PostScriptOutlines` |
| Collections (`.ttc`) | no, `Error::NotAFont` |
| Variable fonts with version 2 of the table `avar` | no, `Error::Damaged("avar")` |
| `GSUB` or `GPOS` version 1.2, or `GDEF` version 1.4. They are new, and few fonts have them | no, `Error::Damaged` with the name of the table |

## What stays

The tables `head`, `hhea`, `hmtx`, `maxp`, `OS/2`, `cmap`, `name`, `glyf`, `loca`, `post`, and `gasp`, and if the font has them, `GPOS`, `GSUB`, and `GDEF` for joining, marks, and kerning, and `fvar`, `avar`, `gvar`, `HVAR`, and `MVAR` for variable fonts.

A variable font stays variable: it becomes one WOFF2 with the same axes and their whole range. A font that is not variable stays that way, and both ends of `font.weights` are its own weight.

## What is left out

- Programs for hinting: `fpgm`, `prep`, `cvt`, and the instructions of each glyph. Screens of today do not need them. On old Windows devices without high density, small text can look a little softer.
- Glyphs that none of the letters needs. The numbers of the others stay, because all rules use them.
- Colours, bitmaps, and SVG: a colour font becomes a plain one. Characters that have nothing but colours, as in most fonts for emoji, are left out, so that the next font shows them.
- Everything for vertical text, the old `kern` table (kerning in `GPOS` stays), rules only for Apple (`morx`) or Graphite (`Silf`), names of glyphs, digital signatures, and tables that this crate does not know.
- Texts in the font other than its names, copyright, trademark, maker, and licence. Those stay, because most free licences ask for it.
- Ready styles of variable fonts, such as "Bold". They are for menus in design programs. Every weight still works.

## Sizes

With the letters of Persian, Arabic, and Western Europe:

| Font | Before | After |
|---|---|---|
| Vazirmatn, variable, TTF | 241 KB | 90 KB |
| Noto Sans Arabic, variable, TTF | 845 KB | 184 KB |
| Scheherazade New, TTF | 332 KB | 65 KB |
| Lalezar, TTF | 290 KB | 39 KB |
| Shabnam, WOFF | 46 KB | 25 KB |

## In a server

Most fonts take between 0.03 and 1.3 seconds of computing in a release build. Variable fonts with many letters or rules take up to 4 seconds, and a font for Chinese, Japanese, or Korean up to 7 if every letter stays. Without optimization it takes much longer, so give dependencies `opt-level = 3` while you develop. In an async server, call `clean` where blocking is allowed, such as `tokio::task::spawn_blocking`. That also turns a panic, which would be a mistake in this crate, into an error. Limit the size of uploads before you read them, and how many fonts are cleaned at the same time.

A hostile file can take some seconds and a few hundred megabytes before it is refused or done, and nothing can stop `clean` halfway. The work grows with `max_unpacked`, so keep that as low as your fonts allow. If strangers upload many files, run it in a process of its own, with limits for memory and time.

`font.name` is text from the file. Escape it before you put it on a page.

Whether somebody may use a font on a website is between them and its maker. This crate does not look at that.

## How it is checked

- Text in Persian and Latin is shaped with [harfrust](https://crates.io/crates/harfrust) before and after: the same glyphs have to stand at the same places with the same outlines.
- Every way to attack it that we found is a test: shared and overlapping tables, endless recursion, changes of points that do not exist, and more.
- 1478 free fonts for many scripts, most of them from Google Fonts, all come out (with `max_unpacked` at 64 MB for the largest). Random texts in each are shaped with HarfBuzz before and after. Only fonts with rules in the tables `kern`, `morx`, or `Silf`, which are left out, differ.
- A few bytes of real fonts are changed at random, table by table, and no file may cause a panic. `ATTACK_SECONDS=60 cargo test damaged -- --nocapture` looks longer than the usual three seconds.
- Before the first release, 37 free fonts for Persian, Arabic, and Latin were drawn in Chrome before and after. No pixel differed.

It stands on [write-fonts and read-fonts](https://github.com/googlefonts/fontations) by Google Fonts, [wuff](https://crates.io/crates/wuff), and [brotli](https://crates.io/crates/brotli). This crate has no unsafe code. Some of those below it do.

## Where a release comes from

Every release is built and published by [GitHub Actions](.github/workflows/release.yml), never from somebody's computer. The `.crate` file has a signed attestation that names the commit and the workflow it was built from, and another one for the list of its dependencies (SBOM). To check the file that crates.io serves:

```sh
curl -fLO https://static.crates.io/crates/safe-webfont/safe-webfont-1.0.2.crate
gh attestation verify safe-webfont-1.0.2.crate --repo jd1378/safe-webfont --signer-workflow jd1378/safe-webfont/.github/workflows/release.yml --source-ref refs/tags/v1.0.2
```

Add `--predicate-type https://cyclonedx.org/bom` to check the list of dependencies. It is also attached to the [release on GitHub](https://github.com/jd1378/safe-webfont/releases).

## License

[MIT](LICENSE). The fonts in `tests/fonts` have their own licences beside them, and are not part of the published crate.
