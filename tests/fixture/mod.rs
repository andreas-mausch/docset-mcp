//! Builder for a minimal self-contained docset fixture.
//!
//! The fixture root contains two docsets exercising both storage layouts:
//!
//! * `example.docset`      — classic layout (HTML under `Documents/`)
//! * `example-tarix.docset` — tarix layout (`tarix.tgz` + `tarixIndex.db`)
//!
//! Everything is generated at test time into a temp directory: no binary
//! blobs in git, and the integration tests never depend on docsets that
//! happen to be installed on the machine.

#![allow(dead_code)] // each integration-test binary uses only part of this

use flate2::write::DeflateEncoder;
use flate2::Compression;
use rusqlite::Connection;
use std::io::Write;
use std::path::{Path, PathBuf};

// ---------------------------------------------------------------------------
// Page content (classic docset)
// ---------------------------------------------------------------------------

pub const CLASSIC_INDEX_HTML: &str = r#"<!DOCTYPE html>
<html>
<head>
  <title>Example Docs</title>
  <style>body { font: 12px sans-serif; }</style>
  <script>var trackingPixel = "should never appear";</script>
</head>
<body>
  <h1>Example Docs</h1>
  <p>The alpha and omega of example documentation.</p>
</body>
</html>
"#;

pub const CLASSIC_WIDGET_HTML: &str = r#"<!DOCTYPE html>
<html>
<head>
  <title>Widget</title>
  <script>document.write("NOISE");</script>
  <noscript><link rel="stylesheet" href="noscript.css"><p>Enable JavaScript to use search.</p></noscript>
</head>
<body>
  <nav>Home API Reference Sidebar Junk</nav>
  <form><input type="text" placeholder="Filter..."></form>
  <h1>Widget</h1>
  <p>A widget is a small interactive component.</p>
  <h2>Methods</h2>
  <ul>
    <li><code>Widget::new()</code> creates a widget.</li>
    <li><code>Widget::get(name)</code> reads a property.</li>
    <li><code>Widget::set(name, value)</code> writes a property.</li>
  </ul>
  <button>Copy item path</button>
</body>
</html>
"#;

/// Mimics the rustdoc >= 1.7x layout: one `<section id="method.*">` per
/// method, used to verify fragment/section extraction.
pub const RUSTDOC_LIKE_HTML: &str = r#"<!DOCTYPE html>
<html>
<head><title>Widget (rustdoc-like)</title></head>
<body>
<section id="main-content"><h1>Struct Widget</h1><p>Intro prose about widgets.</p>
<section id="method.new" class="method"><h4>pub fn new()</h4><p>NEWBERRY creates a brand new widget.</p></section>
<section id="method.fancy" class="method"><h4>pub fn fancy()</h4><p>FANCINESS sets the fancy property.</p><details><summary>Example</summary><p>let w = Widget::fancy();</p></details></section>
<section id="trait-implementations-list"><h2>Trait Implementations</h2><p>TRAITNOISE blanket impls go here.</p></section>
</section>
</body>
</html>
"#;

// Page content (tarix docset)

pub const TARIX_ALPHA_HTML: &str = r#"<!DOCTYPE html>
<html>
<head><title>Alpha</title></head>
<body>
  <h1>Alpha page</h1>
  <p>Alpha lives in the tarix archive.</p>
</body>
</html>
"#;

pub const TARIX_STD_VEC_HTML: &str = r#"<!DOCTYPE html>
<html>
<head><title>std::vec</title></head>
<body>
  <h1>std::vec</h1>
  <p>Stored on disk as std-vec.html but indexed as std%2Dvec.html.</p>
</body>
</html>
"#;

const DOCSET_PLIST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key>
  <string>org.example.docset</string>
  <key>CFBundleName</key>
  <string>Example</string>
  <key>name</key>
  <string>Example</string>
  <key>version</key>
  <string>1.0</string>
</dict>
</plist>
"#;

// ---------------------------------------------------------------------------
// Public entry point
// ---------------------------------------------------------------------------

/// Docset root for integration tests: `$DOCSET_MCP_ROOT` if set (to run the
/// suite against real docsets), otherwise the generated fixture root.
pub fn test_root() -> PathBuf {
    match std::env::var("DOCSET_MCP_ROOT") {
        Ok(p) if !p.is_empty() => PathBuf::from(p),
        _ => root().to_path_buf(),
    }
}

/// Build the fixture root once per test process; the temp directory is kept
/// alive for the lifetime of the process.
pub fn root() -> &'static Path {
    static ROOT: std::sync::OnceLock<TempRoot> = std::sync::OnceLock::new();
    ROOT.get_or_init(|| {
        let dir = tempfile::tempdir().expect("create fixture tempdir");
        build(dir.path());
        TempRoot(dir)
    })
    .0
    .path()
}

/// Documents directory of the classic fixture docset (for tests that add
/// extra pages on the fly).
pub fn classic_documents_dir() -> PathBuf {
    root().join("example.docset/Contents/Resources/Documents")
}

struct TempRoot(tempfile::TempDir);

// ---------------------------------------------------------------------------
// Fixture construction
// ---------------------------------------------------------------------------

fn build(root: &Path) {
    build_classic(&root.join("example.docset"));
    build_tarix(&root.join("example-tarix.docset"));
}

/// Classic layout: `Documents/*.html` on disk, paths indexed verbatim.
fn build_classic(docset: &Path) {
    let docs = docset.join("Contents/Resources/Documents");
    std::fs::create_dir_all(&docs).expect("create Documents dir");
    std::fs::write(docs.join("index.html"), CLASSIC_INDEX_HTML).unwrap();
    std::fs::write(docs.join("widget.html"), CLASSIC_WIDGET_HTML).unwrap();
    std::fs::write(docs.join("rustdoc_like.html"), RUSTDOC_LIKE_HTML).unwrap();
    std::fs::write(docset.join("Contents/Info.plist"), DOCSET_PLIST).unwrap();

    let conn = open_dsidx(docset);
    insert_hits(
        &conn,
        &[
            ("Example", "Guide", "index.html"),
            ("Widget", "Class", "widget.html"),
            ("Widget::get", "Method", "widget.html#get"),
            ("Widget::new", "Method", "widget.html#new"),
            ("Widget::set", "Method", "widget.html#set"),
            // Dash-style menu entry: metadata wrapper in front of the real path.
            (
                "Widget (dash)",
                "Method",
                "<dash_entry_menuDescription=impl%20Widget%20-%20Widget::fancy>widget.html#fancy",
            ),
            // rustdoc-style page with a dash fragment targeting one method.
            ("Widget (rustdoc)", "Struct", "rustdoc_like.html"),
            (
                "Widget::fancy",
                "Method",
                "rustdoc_like.html#//dash_ref_42/Method/fancy/0",
            ),
        ],
    );
}

/// Tarix layout: pages packed into `tarix.tgz`, indexed by `tarixIndex.db`.
fn build_tarix(docset: &Path) {
    let resources = docset.join("Contents/Resources");
    std::fs::create_dir_all(&resources).expect("create Resources dir");
    std::fs::write(docset.join("Contents/Info.plist"), DOCSET_PLIST).unwrap();

    // Long path prefix mirroring how Zeal stores tarix archives in tar.
    let prefix = "example-tarix.docset/Contents/Resources/Documents/";

    // On-disk names: the std::vec page is stored percent-DECODED while its
    // searchIndex entry uses the percent-ENCODED form, which exercises the
    // decoder in Docset::content.
    let mut archive = TarixArchive::new(resources.join("tarix.tgz"));
    let mut entries: Vec<(String, String)> = Vec::new();
    for (stored_name, content) in [
        ("alpha.html", TARIX_ALPHA_HTML),
        ("std-vec.html", TARIX_STD_VEC_HTML),
    ] {
        let offset = archive.append(content.as_bytes());
        // Record = ustar header block + ceil(len/512) data blocks.
        let blocks = 1 + (content.len() as u64).div_ceil(512);
        entries.push((
            format!("{prefix}{stored_name}"),
            format!("1 {offset} {blocks}"),
        ));
    }
    drop(archive);

    let index = Connection::open(resources.join("tarixIndex.db")).unwrap();
    index
        .execute_batch("CREATE TABLE tarindex (path TEXT, hash TEXT);")
        .unwrap();
    for (path, hash) in &entries {
        index
            .execute(
                "INSERT INTO tarindex (path, hash) VALUES (?1, ?2)",
                rusqlite::params![path, hash],
            )
            .unwrap();
    }

    let conn = open_dsidx(docset);
    insert_hits(
        &conn,
        &[
            ("Alpha", "Guide", "alpha.html"),
            ("std::vec", "Module", "std%2Dvec.html"),
        ],
    );
}

fn open_dsidx(docset: &Path) -> Connection {
    let conn = Connection::open(docset.join("Contents/Resources/docSet.dsidx")).unwrap();
    conn.execute_batch(DSIDX_SCHEMA).unwrap();
    conn
}

/// The schema real docsets use (Dash/Zeal compatible).
const DSIDX_SCHEMA: &str = "
CREATE TABLE searchIndex (id INTEGER PRIMARY KEY, name TEXT, type TEXT, path TEXT);
CREATE UNIQUE INDEX apSearchIndex ON searchIndex (name, type, path);
";

fn insert_hits(conn: &Connection, hits: &[(&str, &str, &str)]) {
    for (name, kind, path) in hits {
        conn.execute(
            "INSERT INTO searchIndex (name, type, path) VALUES (?1, ?2, ?3)",
            rusqlite::params![name, kind, path],
        )
        .unwrap();
    }
}

// ---------------------------------------------------------------------------
// Minimal tarix writer
// ---------------------------------------------------------------------------

/// Writes tarix archives: one raw-deflate compressed ustar record per file,
/// concatenated into a single `.tgz` (the format Zeal produces and
/// `src/tarix.rs` reads).
struct TarixArchive {
    file: std::fs::File,
    offset: u64,
}

impl TarixArchive {
    fn new(path: PathBuf) -> Self {
        Self {
            file: std::fs::File::create(&path).unwrap(),
            offset: 0,
        }
    }

    /// Append one file as its own deflate record; returns the record offset.
    fn append(&mut self, content: &[u8]) -> u64 {
        // Encode fully in memory first (DeflateEncoder writes raw deflate,
        // matching what src/tarix.rs's DeflateDecoder expects).
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&ustar_record(content)).unwrap();
        let record = encoder.finish().unwrap();

        self.file.write_all(&record).unwrap();
        let offset = self.offset;
        self.offset += record.len() as u64;
        offset
    }
}

/// A single-file ustar archive: header block + content padded to 512 bytes.
/// Tar checksums are not computed (the reader ignores them) but the layout
/// matches what `tarix::first_regular_entry` walks.
fn ustar_record(content: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; 512];
    out[100..108].copy_from_slice(b"0000644\0"); // mode
    let size = format!("{:011o}\0", content.len());
    out[124..136].copy_from_slice(size.as_bytes());
    out[156] = b'0'; // typeflag: regular file
    out[257..263].copy_from_slice(b"ustar\0");
    out[263..265].copy_from_slice(b"00");
    out.extend_from_slice(content);
    let pad = (512 - content.len() % 512) % 512;
    out.extend_from_slice(&vec![0u8; pad]);
    out
}
