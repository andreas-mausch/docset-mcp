# TODO

## 1. Handle empty anchor elements as section starts

doxygen uses empty `<a class="anchor" id="hash"></a>`: the anchor
itself carries no content. Empty `<a>` elements are already ignored as
sibling noise during upward widening, but when the anchor itself is an
empty element, content should start after it and the cut point be the
next heading (h2/h3) or next anchor.

## 2. Widen past headings (doxygen sections span to page end)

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

## Done

- Support `name` attributes as anchors: `find_by_id`/`has_anchor` now match
  `name` as well as `id`, so Qt/qdoc `<a name="setGeometry">` and Dash
  markers resolve. The raw searchIndex fragment (`//apple_ref/Builtin/mapfile`)
  is already fed as a bare anchor candidate, which matches the injected
  marker verbatim. Because that marker is an empty `<a>` inside a texinfo
  `<dt>` term (body in the following `<dd>`), `extract_section` promotes an
  empty `<a>`/`<li>` host so the section covers the term plus its `<dd>`
  body and cuts at the next term. Verified live on the Bash docset:
  `mapfile` now extracts a ~1.6 KB slice (was the 32 KB full-page fallback)
  with no sibling leakage; Rust/Kotlin/PostgreSQL unchanged.

- Real HTML parsing: `extract_section()` now operates on htmd's own
  html5ever/rcdom DOM (shared parse, no extra crates, no
  serialization). Ids in scripts/comments/attribute values can no
  longer produce false positives; unquoted and upper-case attributes
  work; wrapper nesting (rustdoc's `summary > section#method.*` with
  the body in the sibling docblock, Dash's injected empty `<a>`
  markers) is handled by widening upward past `<summary>` wrappers.
- Crate split into `src/lib.rs` (all logic) + thin `src/main.rs` (CLI
  only); the extraction unit tests now live in `tests/extraction.rs`
  against the public `markdown_from_html()` entry point instead of
  reaching into binary internals.
- Investigated whether tarix provides its own section format: it does
  not. `tarixIndex.db`/`tarindex(path, hash)` maps whole files to byte
  offsets of per-file raw-deflate records in `tarix.tgz` (file level
  only, no anchors); `meta.json` is Zeal feed metadata only. Section
  targeting can therefore only come from the `searchIndex` path
  fragment + HTML anchors — what we consume today. Keeping the current
  approach.

## Open: layout families

Coverage today: rustdoc (verified against the real 1.97.1 docset),
Sphinx/PHP exact anchors, Qt `name` anchors (see Done); doxygen empty
anchors and heading widening see points 1-2. DevDocs sections
only relevant for docset generation. There are no standards below
searchIndex(name, type, path) — fragment schemes are
generator-specific (rustdoc `method.NAME`, javadoc `NAME()`, doxygen
hashes, Apple/Dash `//dash_ref/N/Type/name/i`).

SQLite.org accepted as-is: its div-based site menu leaks a few lines of
nav chrome into every page; no heuristics will be added for that.
Verified states (Oct 2026): Rust exact, Kotlin/PostgreSQL page-per-
symbol exact, fish + Git_Cheatsheet harmless fallbacks, Bash exact via
`name` anchors (see Done), FFmpeg see point 2.

