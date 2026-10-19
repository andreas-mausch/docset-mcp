# TODO

## 1. Real HTML parsing for section extraction (important!)

`extract_section()` in src/main.rs scans raw HTML with string search.
Fundamental design flaw: matches can land anywhere (script/style,
HTML comments, attribute values containing `<`), and unquoted
attributes or letter case are ignored. Goal: DOM-based
(e.g. scraper/markup5ever) -> select([id=...]) -> sibling boundary
-> serialize -> htmd. Until then note: the fallback to the full page
only triggers when truly no anchor matches — false positives are
possible.

## 2. Support `name` attributes as anchors

Qt/qdoc (and Dash generators injecting //dash_ref anchors) write
anchors as `<a name="setGeometry"></a>`, not `id=...` -> currently no
match, falls back to the full page. Extend the lookup to `name=`.

## 3. Handle empty anchor elements correctly

doxygen uses empty `<a class="anchor" id="hash"></a>`: the current
"next same tag" boundary cuts out almost nothing there — the only
case where extraction can be worse than the old full-page fallback.
Rule for empty elements (especially `a`): content starts after the
closing tag, the cut point is the next heading (h2/h3) or next anchor.

## Open: layout families

Coverage today: rustdoc (verified), Sphinx/PHP exact anchors;
Qt/doxygen see points 2-3. DevDocs sections only relevant for
docset generation. There are no standards below
searchIndex(name, type, path) — fragment schemes are
generator-specific (rustdoc `method.NAME`, javadoc `NAME()`, doxygen
hashes, Apple/Dash `//dash_ref/N/Type/name/i`).
