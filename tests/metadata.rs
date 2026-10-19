//! Docset version metadata resolution: the `Info.plist` key wins, else
//! Zeal's `meta.json` carries the upstream `version` (older feeds a
//! `revision`), else the version stays empty.

use docset_mcp::Docset;
use rusqlite::Connection;
use std::path::Path;

/// Build a minimal classic docset with the given plist `version` key and
/// an optional `meta.json` body; returns the scan root.
fn make_docset(dir: &Path, plist_version: Option<&str>, meta: Option<&str>) {
    let resources = dir.join("Contents/Resources");
    std::fs::create_dir_all(resources.join("Documents")).expect("create docs dir");
    let version_line = match plist_version {
        Some(v) => format!("<key>version</key><string>{v}</string>"),
        None => String::new(),
    };
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>com.example.t</string><key>CFBundleName</key><string>T</string>{version_line}</dict></plist>"#
    );
    std::fs::write(dir.join("Contents/Info.plist"), plist).unwrap();
    if let Some(m) = meta {
        std::fs::write(dir.join("meta.json"), m).unwrap();
    }
    let conn = Connection::open(resources.join("docSet.dsidx")).unwrap();
    conn.execute_batch(
        "CREATE TABLE searchIndex (id INTEGER PRIMARY KEY, name TEXT, type TEXT, path TEXT);",
    )
    .unwrap();
}

fn version_of(root: &Path, slug: &str) -> String {
    Docset::scan_all(root)
        .into_iter()
        .find(|d| d.slug == slug)
        .expect("docset discovered")
        .info()
        .expect("info")
        .version
}

#[test]
fn plist_version_wins_over_meta_json() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("a.docset");
    make_docset(
        &dir,
        Some("1.0"),
        Some(r#"{"version":"2.5","revision":"9"}"#),
    );
    assert_eq!(version_of(tmp.path(), "a"), "1.0");
}

#[test]
fn meta_json_version_used_when_plist_lacks_it() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("b.docset");
    make_docset(&dir, None, Some(r#"{"version":"18.4"}"#));
    assert_eq!(version_of(tmp.path(), "b"), "18.4");
}

#[test]
fn meta_json_revision_is_version_fallback() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("c.docset");
    make_docset(&dir, None, Some(r#"{"revision":"7"}"#));
    assert_eq!(version_of(tmp.path(), "c"), "7");
}

#[test]
fn version_empty_when_no_source_declares_one() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("d.docset");
    make_docset(&dir, None, None);
    assert_eq!(version_of(tmp.path(), "d"), "");
}
