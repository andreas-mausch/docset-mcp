#!/usr/bin/env python3
"""Build and query a SQLite FTS5 full-text index over Zeal/Dash docset HTML.

Docsets natively ship only a name index (``searchIndex`` in ``docSet.dsidx``).
This script adds full-text search: it parses each HTML page into one chunk per
heading (h1-h5 with an ``id``), extracts clean text (dropping nav/sidebar/
script noise) and indexes the chunks with SQLite FTS5 (BM25 ranking, Porter
stemming). Each chunk keeps the heading anchor, so a hit can be resolved to the
exact section by the docset-mcp ``get_doc(section=...)`` tool.

Usage:
    build    python3 build_index.py build <Documents_dir> <out.db> --docset NAME
    query    python3 build_index.py query <db> "your search" [--limit N]
    info     python3 build_index.py info <db>

For docsets stored as tarix archives, extract the pages first, e.g.:
    tar -xzf tarix.tgz --wildcards 'Rust.docset/Contents/Resources/Documents/*'
"""

import argparse
import re
import sqlite3
import sys
from html.parser import HTMLParser
from pathlib import Path

# --- HTML -> per-heading text chunks ---------------------------------------

HEADINGS = {"h1", "h2", "h3", "h4", "h5"}
SKIP_TAGS = {"script", "style", "nav", "head", "footer", "aside", "svg"}
# elements whose class smells like navigation chrome, not content
SKIP_CLASS_RE = re.compile(r"\b(sidebar|toc|menu|breadcrumb|out-of-band)\b", re.I)
# HTML5 void elements: never pushed on the element stack, have no end tag
VOID = {"br", "img", "hr", "input", "meta", "link", "source", "area", "base",
        "col", "embed", "param", "track", "wbr"}

MAX_BODY = 20000  # chars per chunk; long sections are truncated


class SectionParser(HTMLParser):
    """Text between heading N and heading N+1 becomes one chunk for N's anchor.

    Tracks an element stack so that an entire skipped subtree (nav, sidebar,
    ...) is dropped regardless of nesting depth.
    """

    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.chunks = []          # list of (anchor, title, body)
        self.cur = None           # [anchor, title_parts, body_parts]
        self._stack = []          # [(tag, is_skipped)] for open, non-void tags
        self._in_heading = False

    # -- helpers
    def _skipped(self):
        return any(f for _, f in self._stack)

    def _flush(self):
        if self.cur:
            anchor, title_parts, body_parts = self.cur
            title = re.sub(r"\s+", " ", "".join(title_parts)).strip()
            body = re.sub(r"\s+", " ", " ".join(body_parts)).strip()
            anchor = anchor or self._derive_anchor(title)
            if title or body:
                self.chunks.append((anchor, title, body))
        self.cur = None

    @staticmethod
    def _derive_anchor(title: str) -> str:
        """Docset generators vary: some rustdoc builds (and Dash variants)
        emit code-header h4s WITHOUT ids. Recover a usable anchor from the
        signature text so hits still map to get_doc(section=...)."""
        m = re.search(r"\b(?:fn|const fn|unsafe fn|extern fn)\s+([A-Za-z0-9_]+)", title)
        if m:
            return m.group(1)
        m = re.search(r"\b(struct|enum|trait|type|mod|macro)\s+([A-Za-z0-9_]+)", title)
        if m:
            return m.group(2)
        slug = re.sub(r"[^A-Za-z0-9]+", "-", title).strip("-").lower()
        return slug[:60]

    # -- HTMLParser callbacks
    def handle_starttag(self, tag, attrs):
        if tag in VOID:
            return
        a = dict(attrs)
        skip = tag in SKIP_TAGS or SKIP_CLASS_RE.search(a.get("class") or "")
        self._stack.append((tag, skip))
        if skip:
            return
        if tag in HEADINGS:
            self._flush()
            self.cur = [a.get("id") or a.get("name") or "", [], []]
            self._in_heading = True

    def handle_endtag(self, tag):
        if tag in VOID:
            return
        for i in range(len(self._stack) - 1, -1, -1):
            if self._stack[i][0] == tag:
                del self._stack[i:]
                break
        if tag in HEADINGS:
            self._in_heading = False

    def handle_data(self, data):
        if self.cur is None or self._skipped():
            return
        (self.cur[1] if self._in_heading else self.cur[2]).append(data)


def doc_chunks(path: Path):
    p = SectionParser()
    p.feed(path.read_text(errors="ignore"))
    p._flush()
    return p.chunks


# --- identifier variants (camelCase / snake_case tokenizing) -----------------

IDENT_RE = re.compile(r"[A-Za-z][A-Za-z0-9_-]{2,}")


def ident_variants(text: str, cap: int = 4000):
    """Extra tokens for `idents` column.

    Notes on FTS5 unicode61 defaults (measured, not guessed):
      * it SPLITS on '_'  -> 'set_len' already matches queries 'set', 'len'
      * it does NOT split camelCase -> 'setCapacity' is one token and
        matches neither 'capacity' nor 'set capacity'
    So we only need variants for camelCase / hyphenated identifiers; the rest
    is duplicated cheaply and improves phrase matching.
    """
    seen, out = set(), []
    for m in IDENT_RE.finditer(text):
        tok = m.group(0)
        variants = []
        if "_" in tok or "-" in tok:
            variants.append(re.sub(r"[_-]+", " ", tok))
        if re.search(r"[a-z][A-Z]|[A-Z]{2,}[a-z]", tok):
            variants.extend(re.findall(r"[A-Z]+(?![a-z])|[A-Z][a-z]+|[a-z0-9]+", tok))
        for v in variants:
            v = v.lower()
            if len(v) >= 3 and v not in seen:
                seen.add(v)
                out.append(v)
                if len(out) >= cap:
                    return out
    return out


# --- database ----------------------------------------------------------------

SCHEMA = """
CREATE VIRTUAL TABLE IF NOT EXISTS docs USING fts5(
    docset UNINDEXED,
    page   UNINDEXED,
    anchor UNINDEXED,
    title,
    body,
    idents,
    tokenize = 'porter unicode61 remove_diacritics 2'
);
"""
# bm25 weights: title hits count 5x, identifier variants 2x, body 1x
BM25 = "bm25(docs, 0,0,0, 5.0, 1.0, 2.0)"
# FTS5 syntax markers; if a query contains none of them we rewrite to OR
FTS_OPS_RE = re.compile(r'"|\b(AND|OR|NOT|NEAR)\b|[()*]')


def fts_query(raw: str, or_mode: bool) -> str:
    """By default bare multi-word queries become OR-of-phrases; BM25 then
    ranks by how many terms hit. Pass --and for strict FTS5 semantics."""
    if not or_mode or FTS_OPS_RE.search(raw):
        return raw
    toks = raw.split()
    if len(toks) < 2:
        return raw
    return " OR ".join('"' + t.replace('"', '""') + '"' for t in toks)


def cmd_build(args):
    src = Path(args.documents_dir)
    db = sqlite3.connect(args.db)
    db.execute(SCHEMA)
    n_pages = n_chunks = 0
    for f in sorted(src.rglob("*.html")):
        page = f.relative_to(src).as_posix()
        chunks = doc_chunks(f)
        if not chunks:  # page without headings: one whole-page fallback chunk
            raw = re.sub(r"<[^>]+>", " ", f.read_text(errors="ignore"))
            chunks = [("", page, re.sub(r"\s+", " ", raw).strip())]
        for anchor, title, body in chunks:
            body = body[:MAX_BODY]
            db.execute("INSERT INTO docs VALUES (?,?,?,?,?,?)",
                       (args.docset, page, anchor, title, body,
                        " ".join(ident_variants(title + " " + body))))
            n_chunks += 1
        n_pages += 1
    db.commit()
    db.close()
    print(f"indexed {n_pages} pages -> {n_chunks} chunks in {args.db}")


def cmd_query(args):
    db = sqlite3.connect(args.db)
    rows = db.execute(
        f"""SELECT docset, page, anchor, title, {BM25} AS score,
                   snippet(docs, 4, '«', '»', ' … ', 16)
            FROM docs WHERE docs MATCH ?
            ORDER BY score LIMIT ?""",
        (fts_query(args.query, not args.and_), args.limit),
    ).fetchall()
    if not rows:
        print("no hits")
        return
    for docset, page, anchor, title, score, snip in rows:
        print(f"{docset}  {page}" + (f"#{anchor}" if anchor else ""))
        print(f"  {title}   [score {score:.2f}]")
        print(f"  {snip}\n")


def cmd_info(args):
    db = sqlite3.connect(args.db)
    n = db.execute("SELECT count(*), docset FROM docs GROUP BY docset").fetchall()
    for count, docset in n:
        print(f"{docset}: {count} chunks")


def main():
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    b = sub.add_parser("build", help="index a Documents directory into FTS5")
    b.add_argument("documents_dir")
    b.add_argument("db")
    b.add_argument("--docset", required=True, help="docset name tag stored in rows")
    b.set_defaults(fn=cmd_build)
    q = sub.add_parser("query", help="BM25 query against an index")
    q.add_argument("db")
    q.add_argument("query")
    q.add_argument("--limit", type=int, default=8)
    q.add_argument("--and", dest="and_", action="store_true",
                   help="require all terms (FTS5 default); default is OR + BM25 ranking")
    q.set_defaults(fn=cmd_query)
    i = sub.add_parser("info", help="show indexed docsets/chunk counts")
    i.add_argument("db")
    i.set_defaults(fn=cmd_info)
    args = ap.parse_args()
    args.fn(args)


if __name__ == "__main__":
    main()
