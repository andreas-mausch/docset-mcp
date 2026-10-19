# TODO

## 1. Widen past headings (doxygen sections span to page end)

Found live with the FFmpeg docset (doxygen HTML, 49k entries): the
member anchor `<a id="hash">` sits inside `<h2 class="memtitle">`
within `div.memitem`. Extraction finds the anchor, but the slice starts
at the `<a>` and its sibling walk swallows all following `div.memitem`
members (av_log -> 200 KB instead of one member). The `<summary>`
widening rule generalizes: when the anchor's parent is a heading
(`h1`-`h6`), widen to the parent element first — the cut then lands on
the next same-tag sibling (the next `div.memitem`) and yields exactly
one member. Re-test with FFmpeg `av_log` after the change (fixture:
doxygen-style `div.memitem > h2.memtitle > a#hash` + sibling memitems).

## Open: layout families

Coverage today: rustdoc (verified against the real 1.97.1 docset),
Sphinx/PHP exact anchors, Qt `name` anchors, doxygen empty `<a>` markers
resolved as term/heading section starts; further heading widening see
point 1. DevDocs sections only relevant for docset generation. There are
no standards below searchIndex(name, type, path) — fragment schemes are
generator-specific (rustdoc `method.NAME`, javadoc `NAME()`, doxygen
hashes, Apple/Dash `//dash_ref/N/Type/name/i`).

SQLite.org accepted as-is: its div-based site menu leaks a few lines of
nav chrome into every page; no heuristics will be added for that.
Verified states (Oct 2026): Rust exact, Kotlin/PostgreSQL page-per-
symbol exact, fish + Git_Cheatsheet harmless fallbacks, Bash exact via
`name` anchors, FFmpeg see point 1.
