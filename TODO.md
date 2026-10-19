# TODO

## 1. Create a JavaCard docset (none exists)

Checked all 981 docsets in the official Zeal/Dash feeds + user
contributions (Oct 2026): nothing for JavaCard, JCOP or GlobalPlatform —
only Java SE/EE/Jakarta. But the raw material exists: the Oracle Java
Card Development Kit (current: v26.0, https://www.oracle.com/java/
technologies/javacard-downloads.html) ships the javadoc HTML for
`javacard.framework` / `javacardx.*`.

Plan:
1. Download the API-doc/devkit zip, extract the javadoc folder.
2. Convert with https://github.com/william8th/javadocset
   (`javadocset javacard <javadoc-dir>`) — produces a classic-layout
   `.docset` (Info.plist + `Documents/` + `docSet.dsidx`).
3. Drop it into the Zeal docset root; docset-mcp scans the directory
   directly, so it works even without Zeal.
4. Verify over MCP (`APDU`, `Applet.select`, …). Expected to behave like
   the Spring Boot javadoc-8 case (detail-block scope) — a second
   real-world datapoint for the extractor.

JCOP itself stays out of scope: its docs are PDFs, largely vendor-
restricted; no realistic docset source.

## 2. Evaluate fulltext-search

`fulltext-search/` (this repo) contains a PoC + guide: HTML pages → per-
heading text chunks → SQLite FTS5 (BM25). Docsets themselves only ship name
search (`searchIndex`), so this is currently the only full-text story;
`dash_keyword` was examined and rejected (see the PoC README).

Context: this gap is chronic upstream — zeal#280 ("Add full text search")
has been open since Feb 2015, "zero progress" per maintainers, now tagged
p3/icebox with no owner. SQLite FTS was literally suggested there in 2016.
The blocker (Zeal won't touch the Dash-owned docset format) is sidestepped
by us via a sidecar index next to the docsets. Meanwhile Dash 8 shipped
native docset FTS — see item 3.

Pilot results: Bash docset fully indexed (132 pages → 154 chunks); Rust
`std/vec/*` (7 pages → 1316 chunks, tarix extraction < 2 s). Natural
queries like "force vector length initialized elements unsafe" rank
`struct.Vec.html#set_len` first, and derived anchors (`fn`-name recovery
for Dash-generated pages without heading ids) feed straight into
`get_doc(section=...)`.

Evaluate / decide:
1. Noise filter quality on the remaining docsets — especially Kotlin /
   Spring Boot javadoc-style markups (anchor derivation is generator-
   dependent; class-based `sidebar|toc|…` skip is a heuristic).
2. Full Rust build: cost, index size, chunk count vs. the estimate
   (~500 k–1 M chunks) in the PoC README.
3. Integration shape: `rusqlite` (features `bundled`, `fts5`), index files
   next to the docsets vs. a cache dir, one db per docset + `ATTACH`,
   per-docset top-k vs. merged ranking.
4. Tool surface: `search_fulltext(query, docset?, limit?)` with the OR-
   rewriting + BM25 from the PoC; who owns index builds (server on first
   use? external `docset-mcp index` subcommand?).
5. Porter stemming is English-only — confirm no docset in regular use is
   affected before wiring it in.

## 3. Compare with https://github.com/Kapeli/dash-mcp-server

The official MCP server by Dash's author (MIT, Python 3.12+/uv, 186 ★,
explicitly "work in progress", 43 commits). First read (Oct 2026):

- Architecture: it is an API bridge to the **Dash 8 macOS app** — requires
  macOS + Dash running. docset-mcp instead reads docset files directly
  (incl. our tarix storage), standalone binary, no app, cross-platform.
- Tools: `list_installed_docsets`, `search_documentation`,
  `load_documentation_page`, `enable_docset_fts`.
- Notable: **Dash 8 has native docset full-text search** (the
  `enable_docset_fts` tool). Worth investigating how Dash builds/uses
  that index — it may inform or even replace parts of item 2.

Compare:
1. Feature matrix: section-level extraction (we have `get_doc(section=)`;
   theirs loads whole pages via `load_url`), tarix storage, snippet
   quality, ranking, cross-docset search.
2. FTS approach: Dash 8 native FTS vs. our FTS5 sidecar (item 2) —
   index-on-demand UX in Dash is a good design reference.
3. What to adopt: e.g. tool-naming ergonomics, `mcp-name` registry
   metadata (`server.json`), their `.plugin` packaging idea?
4. Differentiation to keep in mind for the README: platform independence,
   read-only file access, version-pinned offline lookup vs. app-coupled.

## 4. Create a Micronaut docset (none exists)

Checked the Zeal-mirrored user-contributions feed (626 entries,
Oct 2026): no Micronaut. The official Zeal feed endpoint could not be
probed programmatically (old `feeds/files.json` URLs are 404) — verify
manually in the Dash/Zeal UI before building; if it does exist, this
item downgrades to "check version freshness" only.

Raw material is good:
1. API docs: Micronaut publishes javadoc for its modules (`io.micronaut.*`
   on javadoc.io, also `-javadoc.jar` on Maven Central — unzip instead of
   scraping). Scope decision first: one merged docset vs. per module
   (recommend one docset, `Micronaut`, covering core + inject/http/server
   + data + security; everything else bloats and dilutes name search).
2. Guides: docs.micronaut.io is Asciidoctor HTML — a second docset
   ("Micronaut Guide") is feasible like the Spring Boot reference case,
   but the javadoc docset alone is the higher-value first increment.
3. Convert the javadoc tree with https://github.com/william8th/javadocset
   (same path as item 1; verify it handles current JDK javadoc output —
   known weak spot is JDK 17+ markup).
4. Test over MCP; as a javadoc-family docset it feeds the same extractor
   datapoints as item 1 and the Spring Boot javadoc-8 case.
5. Upstream bonus: submit as Dash-User-Contributions PR → lands in the
   Zeal mirror, benefits everyone.

Note: JavaCard docset generation is already covered — see item 1.
