//! Docset discovery, search and content extraction.
//!
//! Supports both classic docsets (`Contents/Resources/Documents/**.html` on disk)
//! and the newer tarix-packed layout used by Zeal downloads
//! (`Contents/Resources/tarix.tgz` + `tarixIndex.db`).

use crate::tarix;
use anyhow::{bail, Context, Result};
use rusqlite::{Connection, OpenFlags};
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Docset {
    /// Directory slug, e.g. `Rust` or `python_3`.
    pub slug: String,
    /// Human readable name from Info.plist.
    pub name: String,
    /// CFBundleIdentifier, e.g. `com.kapeli.dashdoc`.
    pub id: String,
    /// Docset version string.
    pub version: String,
    /// Path to `Contents/Resources/docSet.dsidx`.
    dsidx: PathBuf,
    /// Classic on-disk documents directory, if present.
    documents_dir: Option<PathBuf>,
    /// (archive, index) pair for tarix-packed docsets.
    tarix: Option<(PathBuf, PathBuf)>,
}

#[derive(Debug, Serialize)]
pub struct DocsetInfo {
    pub slug: String,
    pub name: String,
    pub id: String,
    pub version: String,
    pub entries: i64,
    pub storage: &'static str,
}

#[derive(Debug, Serialize)]
pub struct SearchHit {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub path: String,
}

/// Default Zeal docset root on Linux (note: capitalized `Zeal/Zeal`, Qt layout).
pub fn default_root() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/".into());
    PathBuf::from(home)
        .join(".local")
        .join("share")
        .join("Zeal")
        .join("Zeal")
        .join("docsets")
}

pub fn root_from_env_or_default() -> PathBuf {
    match std::env::var("DOCSET_MCP_ROOT") {
        Ok(p) if !p.is_empty() => PathBuf::from(p),
        _ => default_root(),
    }
}

impl Docset {
    /// Scan `root` for `.docset` bundles (one level of nesting tolerated).
    pub fn scan_all(root: &Path) -> Vec<Docset> {
        let mut found = Vec::new();
        if let Ok(entries) = std::fs::read_dir(root) {
            for e in entries.flatten() {
                let p = e.path();
                collect_docset(&p, &mut found);
                if p.is_dir() {
                    if let Ok(inner) = std::fs::read_dir(&p) {
                        for i in inner.flatten() {
                            collect_docset(&i.path(), &mut found);
                        }
                    }
                }
            }
        }
        found.sort_by(|a, b| a.slug.cmp(&b.slug));
        found
    }

    fn open_read_only(path: &Path) -> Result<Connection> {
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .with_context(|| format!("opening {}", path.display()))
    }

    pub fn info(&self) -> Result<DocsetInfo> {
        let conn = Self::open_read_only(&self.dsidx)?;
        let entries: i64 = conn
            .query_row("SELECT count(*) FROM searchIndex", [], |r| r.get(0))
            .unwrap_or(0);
        Ok(DocsetInfo {
            slug: self.slug.clone(),
            name: self.name.clone(),
            id: self.id.clone(),
            version: self.version.clone(),
            entries,
            storage: if self.tarix.is_some() {
                "tarix"
            } else {
                "documents"
            },
        })
    }

    /// Resolve a user-supplied docset reference (slug, bundle id or name).
    pub fn find<'a>(all: &'a [Docset], reference: &str) -> Option<&'a Docset> {
        let needle = reference.trim().to_lowercase();
        let strip = |s: &str| s.replace([' ', '_', '-', '.'], "").to_lowercase();
        all.iter().find(|d| d.slug.to_lowercase() == needle).or_else(|| {
            all.iter().find(|d| {
                d.id.to_lowercase() == needle || d.name.to_lowercase() == needle
            })
        }).or_else(|| {
            let n = strip(&needle);
            all.iter().find(|d| strip(&d.slug) == n || strip(&d.name) == n)
        })
    }

    /// Search `searchIndex` by name: exact matches first, then prefix, then substring.
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>> {
        let query = query.trim();
        if query.is_empty() {
            bail!("query must not be empty");
        }
        let conn = Self::open_read_only(&self.dsidx)?;
        let limit = limit.clamp(1, 100) as i64;

        let mut seen: Vec<String> = Vec::new();
        let mut hits: Vec<SearchHit> = Vec::new();

        let mut collect = |sql: &str, param: String| -> Result<()> {
            let mut stmt = conn.prepare_cached(sql)?;
            let rows = stmt.query_map(rusqlite::params![param, limit], |r| {
                Ok(SearchHit {
                    name: r.get(0)?,
                    kind: r.get(1)?,
                    path: r.get(2)?,
                })
            })?;
            for row in rows.flatten() {
                if hits.len() as i64 >= limit {
                    break;
                }
                if !seen.contains(&row.path) {
                    seen.push(row.path.clone());
                    hits.push(row);
                }
            }
            Ok(())
        };

        collect(
            "SELECT name, type, path FROM searchIndex WHERE name = ?1 COLLATE NOCASE ORDER BY name LIMIT ?2",
            query.to_string(),
        )?;
        collect(
            "SELECT name, type, path FROM searchIndex WHERE lower(name) LIKE lower(?1) || '%' ESCAPE '\\' ORDER BY name LIMIT ?2",
            like_escape(query),
        )?;
        collect(
            "SELECT name, type, path FROM searchIndex WHERE lower(name) LIKE '%' || lower(?1) || '%' ESCAPE '\\' ORDER BY name LIMIT ?2",
            like_escape(query),
        )?;

        Ok(hits)
    }

    /// Fetch raw content for a docset-relative document path (fragment stripped).
    pub fn content(&self, path: &str) -> Result<Vec<u8>> {
        let rel = path.split('#').next().unwrap_or("").trim_start_matches('/');
        // Dash stores menu metadata inline in indexed paths:
        // "<dash_entry_menuDescription=…>real/path" or "<dash_target=…><dash_content=…>path".
        let rel = strip_dash_wrappers(rel);
        if rel.is_empty() {
            bail!("empty document path");
        }

        // 1) Classic layout: files on disk.
        if let Some(dir) = &self.documents_dir {
            let full = dir.join(rel);
            // Guard against path traversal out of the Documents directory.
            if full.starts_with(dir) {
                if let Ok(bytes) = std::fs::read(&full) {
                    return Ok(bytes);
                }
            }
            bail!("file not found on disk: {}", full.display());
        }

        // 2) tarix layout.
        let (archive, index) = self
            .tarix
            .as_ref()
            .with_context(|| format!("docset {} has neither Documents/ nor tarix", self.slug))?;
        let conn = Self::open_read_only(index)?;

        let root_prefix = tarix_root_prefix(&conn)?;
        for candidate in [rel.to_string(), percent_decode(rel)] {
            let key = format!("{root_prefix}Contents/Resources/Documents/{candidate}");
            let hash: Option<String> = conn
                .query_row(
                    "SELECT hash FROM tarindex WHERE path = ?1 COLLATE NOCASE",
                    rusqlite::params![key.clone()],
                    |r| r.get(0),
                )
                .ok();
            if let Some(hash) = hash {
                let (offset, blocks) = tarix::parse_hash(&hash)
                    .with_context(|| format!("unparsable tarix hash for {key}"))?;
                return tarix::read_entry(archive, offset, blocks);
            }
        }
        bail!("document not found in tarix archive: {rel}");
    }
}

fn tarix_root_prefix(conn: &Connection) -> Result<String> {
    let sample: String = conn
        .query_row(
            "SELECT path FROM tarindex WHERE path LIKE '%.docset/%' LIMIT 1",
            [],
            |r| r.get(0),
        )
        .context("tarindex empty or unexpected layout")?;
    let marker = ".docset/";
    match sample.find(marker) {
        Some(pos) => Ok(sample[..pos + marker.len()].to_string()),
        None => bail!("unexpected tarindex path: {sample}"),
    }
}

/// Strip Dash's inline path metadata wrappers, e.g.
/// `<dash_entry_menuDescription=impl Foo - Bar>real/path.html` -> `real/path.html`.
#[doc(hidden)] // exposed for integration tests only
pub fn strip_dash_wrappers(s: &str) -> &str {
    let mut s = s;
    while let Some(rest) = s.strip_prefix('<') {
        match rest.find('>') {
            Some(end) => s = &rest[end + 1..],
            None => break, // unterminated wrapper: leave as-is
        }
    }
    s
}

/// Escape LIKE wildcards (with backslash as escape character).
#[doc(hidden)] // exposed for integration tests only
pub fn like_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' | '%' | '_' => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out
}

/// Minimal percent-decoding (docset index paths occasionally use it).
#[doc(hidden)] // exposed for integration tests only
pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Build a Docset from a `.docset` bundle directory, if it has a usable index.
fn collect_docset(path: &Path, out: &mut Vec<Docset>) {
    let name_os = match path.file_name() {
        Some(n) => n.to_string_lossy().to_string(),
        None => return,
    };
    if !name_os.ends_with(".docset") || !path.is_dir() {
        return;
    }
    let slug = name_os.trim_end_matches(".docset").to_string();
    let contents = path.join("Contents");
    let resources = contents.join("Resources");
    let dsidx = resources.join("docSet.dsidx");
    if !dsidx.is_file() {
        return;
    }

    let documents_dir = [resources.join("Documents"), contents.join("Documents")]
        .into_iter()
        .find(|p| p.is_dir());
    let tarix_archive = resources.join("tarix.tgz");
    let tarix_index = resources.join("tarixIndex.db");
    let tarix = if tarix_archive.is_file() && tarix_index.is_file() {
        Some((tarix_archive, tarix_index))
    } else {
        None
    };
    if documents_dir.is_none() && tarix.is_none() {
        return;
    }

    let (name, id, version) = read_docset_meta(path, &slug);
    out.push(Docset {
        slug,
        name,
        id,
        version,
        dsidx,
        documents_dir,
        tarix,
    });
}

/// Resolve the display name, bundle id and version from two places: the
/// classic Dash `Contents/Info.plist` and the Zeal `meta.json` written
/// beside the bundle. The plist supplies the Dash keys; Zeal records the
/// upstream `version` (older feeds a `revision`) only in `meta.json`.
fn read_docset_meta(docset_dir: &Path, fallback: &str) -> (String, String, String) {
    let dict = plist::Value::from_file(docset_dir.join("Contents/Info.plist"))
        .ok()
        .and_then(|v| v.into_dictionary());
    let get = |keys: &[&str]| -> String {
        dict.as_ref()
            .and_then(|d| {
                keys.iter().find_map(|k| {
                    d.get(k).and_then(|v| v.as_string().map(String::from))
                })
            })
            .unwrap_or_default()
    };

    let meta = std::fs::read_to_string(docset_dir.join("meta.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok());
    let mget = |key: &str| -> String {
        meta.as_ref()
            .and_then(|m| m.get(key))
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string()
    };

    let name = {
        let n = get(&["name", "CFBundleDisplayName", "CFBundleName"]);
        if n.is_empty() {
            // Prefer Zeal's human title, then its slug-style name.
            let t = [mget("title"), mget("name")]
                .into_iter()
                .find(|s| !s.is_empty());
            t.unwrap_or_else(|| fallback.to_string())
        } else {
            n
        }
    };
    let id = {
        let i = get(&["CFBundleIdentifier"]);
        if i.is_empty() { mget("name") } else { i }
    };
    // Version: the plist key when present, else Zeal's upstream version,
    // else its revision counter.
    let version = [
        get(&["version", "CFBundleShortVersionString"]),
        mget("version"),
        mget("revision"),
    ]
    .into_iter()
    .find(|s| !s.is_empty())
    .unwrap_or_default();

    (name, id, version)
}

