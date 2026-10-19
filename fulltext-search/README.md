# fulltext-search — FTS5 full-text search over docsets (PoC + guide)

Docsets natively provide **name search only**: the `searchIndex` table in
`docSet.dsidx` is a `(name, type, path)` list. This directory contains a
standalone proof of concept that adds real full-text search:

```
HTML pages ──► text chunks per heading anchor ──► SQLite FTS5 (BM25)
```

so a natural-language query like

> "force vector length initialized elements unsafe"

returns the exact section `struct.Vec.html#set_len`, which the MCP server's
`get_doc(section=...)` can resolve into markdown. The search tool only needs
good *hits*, not good text — section extraction stays where it is.

## Quick start

```sh
# 1) Get the HTML out of the docset.
#    Classic Zeal layout: directly available under
#    <Docset>.docset/Contents/Resources/Documents/
#    tarix storage (this repo's packing): extract from the tar,
#    gzip scanning of Rust's 145 MB took < 2 s:
tar -xzf tarix.tgz --wildcards 'Rust.docset/Contents/Resources/Documents/*'

# 2) Build an index (one db per docset, or run once per docset into one db):
python3 build_index.py build Documents/ rust.db --docset rust

# 3) Query (default: multi-word queries become OR, ranked by BM25):
python3 build_index.py query rust.db 'force vector length initialized elements unsafe'
python3 build_index.py query rust.db '"spare capacity"'        # phrase passthrough
python3 build_index.py query rust.db --and 'btree map set'     # strict AND
python3 build_index.py info rust.db
```

No dependencies beyond CPython + its stdlib sqlite3 (FTS5 is enabled in every
stock SQLite build since 3.9).

## How it works

1. **Chunking per heading (h1–h5).** Text between heading *N* and *N+1* is one
   chunk keyed by *N*'s anchor. Small docs → precise BM25, and the anchor comes
   for free. Pages without headings get one whole-page fallback chunk.
2. **Noise removal.** `script/style/nav/aside/footer/svg` plus elements whose
   class matches `sidebar|toc|menu|breadcrumb|out-of-band` are dropped via an
   element stack (whole subtree, any nesting). Without this, rustdoc sidebars
   repeat every method name per page and ranking drowns in TOC spam.
3. **Anchor recovery.** Dash-generated rustdoc pages emit
   `<h4 class="code-header">` *without* an `id` (Dash uses its own
   `dash_ref_N` scheme). `_derive_anchor()` recovers `fn NAME` / `struct NAME`
   / … from the signature text, so `set_len` and friends get useful anchors.
   Anchor quality is **generator-dependent** — verify per docset.
4. **Tokenizer facts (measured on stock SQLite):**
   * `unicode61` **splits on `_`**: query `set` already matches `set_len` ✔
   * it does **not** split camelCase: query `capacity` misses `setCapacity` ✘
     → the `idents` column stores extra variants (camelCase parts,
     underscore/hyphen splits), which fixes Kotlin/Java/Spring-style names.
   * `porter` stemming: English only (fine for all major docsets).
5. **Query rewriting.** FTS5's implicit operator is **AND**, which returns
   empty results for keyword salad. Bare multi-word queries are rewritten to
   `"a" OR "b" …` and BM25 ranks by coverage. Any query containing FTS5 syntax
   (`"…"`, `AND/OR/NOT/NEAR`, `(`, `*`) passes through untouched — so prefix
   search (`resize*`) still works.
6. **Ranking.** `bm25(docs, 0,0,0, 5.0, 1.0, 2.0)`: title hits ×5, identifier
   variants ×2, body ×1; `page`/`anchor`/`docset` are `UNINDEXED`.

## Measured numbers (this machine)

| docset | pages | chunks | notes |
|---|---|---|---|
| Bash (GNU manual) | 132 | 154 | index ≈ 0.8 MB |
| Rust, `std/vec/*` only | 7 | 1316 | `Vec.html` alone ≈ 320 sections |
| Rust, full (estimate) | 72 k | ~500 k–1 M | index in the 1–2 GB text class; full build a few minutes, single-threaded |

Rebuild strategy: full rebuild per docset is cheap enough; `tarixIndex.db`
hashes per file can drive incremental invalidation later.

## Integrating into docset-mcp (Rust)

* `rusqlite` with features `["bundled", "fts5"]` → self-contained, no system
  dependency. Query the db the Python script produced.
* Multiple per-docset indexes: `ATTACH` at runtime, or one db per docset and
  fan out queries, merging by normalized BM25 (or per-docset top-k — good
  enough for an agent).
* Result row = `(docset, page, anchor)`: hand `page` + `anchor` to the existing
  `get_doc(section=...)` path — the anchor from `fn`-derivation matches the
  same name-based section resolution the tool already does.
* Suggested tool surface: `search_fulltext(query, docset?, limit?)`.

## Caveats / open ends

* `MAX_BODY = 20 000` chars per chunk; mega-sections are truncated (Vec's
  trait-impl soup is chunked fine, but check your docsets).
* Class-based noise filter is a heuristic — a docset with unusual markup may
  need its own patterns (or an allowlist container like `main`/`article`).
* Porter stemming is aggressive on English (`length`→`length`), harmless here,
  but wrong language docsets would need a different stemmer.
* Snippet markers in the CLI use `«»`; a server would use plain tags.
* The pilot script indexes `.html` recursively; PDF-only docsets are out of scope.

## Alternatives considered (and rejected)

* **ZIM/libzim** (proposed in zeal#280): container + embedded Xapian, GPLv2 —
  wrong tool for section-level search over existing docsets; full analysis in
  [sqlite-fts5-vs-zim.md](sqlite-fts5-vs-zim.md).
* **`dash_keyword` table** (`word → path, weight`): not present in any of the
  installed docsets, exact-word-match only, no BM25/stemming/phrases/snippets,
  page-level only — you'd build the same extraction pipeline and get a weaker
  query layer. Only worthwhile for Dash-desktop compatibility.
* **ripgrep over extracted HTML**: zero build, but no ranking and no chunk/anchor
  granularity; noise from nav makes it noisy fast.
* **Tantivy/Meilisearch**: better search quality ceiling, new infrastructure —
  unnecessary next to "already have SQLite everywhere".
* **Embeddings**: API symbols are exact tokens, not fuzzy concepts; BM25 wins
  here and stays offline.
