//! Cleans one font: `cargo run --release --example clean -- in.ttf out.woff2 [characters to keep]`.

use safe_webfont::{Options, clean};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args().skip(1);
    let (Some(from), Some(to)) = (arguments.next(), arguments.next()) else {
        return Err("usage: clean IN OUT [CHARACTERS]".into());
    };
    let options = arguments.next().map_or(Options::new(), |characters| Options::new().keep(characters.chars()));
    let file = std::fs::read(from)?;
    let font = clean(&file, &options)?;
    println!("{:?}, weights {:?}, {} characters", font.name, font.weights, font.characters.len());
    println!("{} bytes, from {}", font.woff2.len(), file.len());
    Ok(std::fs::write(to, font.woff2)?)
}
