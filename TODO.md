# TODO

## Open: layout families

Coverage today: rustdoc (verified against the real 1.97.1 docset),
Sphinx/PHP exact anchors, Qt `name` anchors, doxygen empty `<a>` markers
resolved as term/heading section starts (FFmpeg verified: every member
anchor `<a id>` scopes to exactly one `div.memitem`; entries that look
huge, e.g. the `av_log` macro, are a single member whose body is a large
"Referenced by" list, not sibling bleed). DevDocs sections only relevant
for docset generation. There are no standards below searchIndex(name,
type, path) — fragment schemes are generator-specific (rustdoc
`method.NAME`, javadoc `NAME()`, doxygen hashes, Apple/Dash
`//dash_ref/N/Type/name/i`).

SQLite.org accepted as-is: its div-based site menu leaks a few lines of
nav chrome into every page; no heuristics will be added for that.
Verified states (Oct 2026): Rust exact, Kotlin/PostgreSQL page-per-
symbol exact, fish + Git_Cheatsheet harmless fallbacks, Bash exact via
`name` anchors, FFmpeg one member per anchor.
