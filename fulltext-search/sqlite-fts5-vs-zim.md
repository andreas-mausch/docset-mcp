# Decision record: SQLite FTS5 vs. ZIM/libzim as the full-text backend

Date: 2026-10 · Status: **decided — FTS5** · Relates to: [README.md](README.md),
[TODO.md item 2/3](../TODO.md)

## Question

[zeal#280](https://github.com/zealdocs/zeal/issues/280) (the long-open "add
full-text search" request, 2015→open) has a 2017 comment proposing
[libzim](https://github.com/openzim/libzim) instead of SQLite: ZIM supposedly
brings compression *and* Xapian search for free. Is ZIM a better fit for
docset-mcp's full-text needs than the FTS5 sidecar index?

## What ZIM actually is

Three things often conflated:

1. **ZIM = container format**: zstd-compressed clusters of MIME content
   (HTML + resources) with byte-level random access. Designed for shipping
   whole offline wikis as one file (Kiwix ecosystem).
2. **FTS in ZIM = an embedded Xapian database** in the archive's `X:`
   namespace. ZIM itself specifies no search; readers get it via libzim.
3. **libzim = the reference C++ implementation** of read/write (GPLv2).
   openZIM's indexer populates the Xapian index **per article (path)**, with
   its own tokenizing/stemming — readers cannot re-chunk it.

So "use ZIM" really means "convert docsets into ZIM archives and query
libzim's embedded Xapian index".

## Evaluation for our purposes

Requirements: read existing Zeal/Dash docsets (incl. tarix storage) →
full-text hits at **section/heading-anchor level** → feed
`get_doc(section=…)`; single static Rust binary, offline, read-only,
permissively licensed.

| Axis | ZIM (+embedded Xapian) | SQLite FTS5 | Winner |
|---|---|---|---|
| Format fit | one-way **conversion** of every docset (content duplication, link rewriting, no off-the-shelf docset→zim tooling) | reads what exists; index is a sidecar, docsets stay untouched | **FTS5** |
| Hit granularity | Xapian indexes articles (=pages); section hits only via per-heading pseudo-articles, which breaks the content model | free chunking per heading, anchor as a column — the core feature of our index | **FTS5** |
| Rust integration | no maintained pure-Rust reader for the search index: `zim` crate reads/extracts (no Xapian FTS), `libzim-rs` is very young; realistically FFI against C++ libzim | `rusqlite` with `bundled` + `fts5`, battle-tested | **FTS5** |
| License | libzim **and** Xapian are **GPLv2** → copyleft implications when linked into a distributable static binary | SQLite is public domain | **FTS5** (potential showstopper) |
| Ranking power | Xapian as an engine is stronger (proximity models, tuning breadth) — but inside ZIM you don't control its indexer/tokenizer | BM25 with per-column weights, phrases, `NEAR`, prefixes; ample at docset scale | draw-to-Xapian, **muted by embedding** |
| Compression/size | zstd clusters, scales to multi-GB Wikipedia archives | FTS5 index ≈ text size; our tarix already solves container+compression | wash |
| Build pipeline | scraper-class conversion per docset; reindex ≈ rebuild the archive | ~250-line parser, full rebuild in minutes | **FTS5** |
| Update strategy | archive content is immutable by design | rebuild or incremental per-file (tarix hashes available) | **FTS5** |

### The Xapian nuance

Standalone Xapian (no ZIM) would fix the granularity problem — but it
retains the two hard ones: **C++ FFI** and **GPLv2**. This is exactly where
"better engine" meets "my architecture", and for a read-only offline tool the
architecture wins. The quality gap that justifies it would need search
features (proximity ranking, faceting, multilingual stemming at scale) that
API documentation lookup simply does not exercise.

### Where ZIM *is* the right tool

As a **content source**, not a search backend: Kiwix ships rich curated
archives (Wikipedia, MDN, Stack Exchange). "docset-mcp can expose `.zim`
files as an additional source" is a legitimate future *feature* — title/patience
search is doable with the pure-Rust `zim` crate; anything beyond that hits
the libzim wall again (or one indexes the extracted HTML into FTS5… which
closes the circle: FTS5 ends up as the answer either way).

## Decision

SQLite FTS5 as the full-text backend, built per-docset as a sidecar next to
untouched docset files. ZIM reconsidered only if/when curated Kiwix archives
become a desired *content source* — as a separate feature, tracked separately
from the FTS decision.
