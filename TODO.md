# TODO

## 1. Support `name` attributes as anchors

Qt/qdoc (and Dash generators injecting //dash_ref anchors) write
anchors as `<a name="setGeometry"></a>`, not `id=...` -> currently no
match, falls back to the full page. The DOM-based lookup in
`extract_section()` makes this a one-line extension (also compare the
`name` attribute).

## 2. Handle empty anchor elements as section starts

doxygen uses empty `<a class="anchor" id="hash"></a>`: the anchor
itself carries no content. Empty `<a>` elements are already ignored as
sibling noise during upward widening, but when the anchor itself is an
empty element, content should start after it and the cut point be the
next heading (h2/h3) or next anchor.

## Done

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
Sphinx/PHP exact anchors; Qt/doxygen see points 1-2. DevDocs sections
only relevant for docset generation. There are no standards below
searchIndex(name, type, path) — fragment schemes are
generator-specific (rustdoc `method.NAME`, javadoc `NAME()`, doxygen
hashes, Apple/Dash `//dash_ref/N/Type/name/i`).

