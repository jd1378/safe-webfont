# Changelog

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [Semantic Versioning](https://semver.org/).

The bytes of a cleaned font are not part of what a version number promises: a new version of this crate, or of one it uses, can write the same font a little differently. A release may also refuse files that would do harm.

## [Unreleased]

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
