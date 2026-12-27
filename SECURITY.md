# Security

## Report a vulnerability

Please report it privately, not in a public issue: open the repository's Security tab and choose "Report a vulnerability" ([direct link](https://github.com/jd1378/safe-webfont/security/advisories/new)). Say which version you use, and add the file that shows the problem. Please wait for a fixed version before you publish details.

Fixes go into the latest release.

Report privately any file that

- makes `clean` panic, end the program, run for more than ten seconds on a usual computer, or use more than a gigabyte of memory, with the limit that `Options` has by default;
- comes out with hinting programs, or with a table that the README does not list under "What stays";
- comes out in a form that crashes a browser or a font reader.

## What this crate promises, and what not

It has no unsafe code, but some crates below it do. It checks what it reads, and writes only what it has understood. It does not know the mistakes of every program that shows fonts. Browsers check fonts once more before they use them, and that second look is still needed.
