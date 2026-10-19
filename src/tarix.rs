//! Reader for the tarix archive format used by recent Zeal docsets.
//!
//! Layout facts (derived from Zeal's own `tarixarchive.cpp`, GPL-3.0):
//! * `tarixIndex.db` table `tarindex(path, hash)` where `hash = "<gen> <offset> <blockCount>"`.
//! * Despite the `.tgz` name the file is *also* a complete gzip tar of
//!   the docset (comment `TARIX COMPRESSED v2`), keeping plain-tar tools
//!   functional; the offset index exists purely for random access.
//! * At byte `offset` inside `tarix.tgz` sits a **raw deflate** stream (no gzip/zlib
//!   wrapper, equivalent to `inflateInit2(-MAX_WBITS)`).
//! * Inflating it yields one tar segment of `blockCount * 512` bytes containing a
//!   single regular file entry, possibly preceded by GNU long-name (`L`) or PAX
//!   (`x`/`g`) headers which must be skipped.

use anyhow::{Context, Result};
use flate2::read::DeflateDecoder;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

const TAR_BLOCK: u64 = 512;
/// Upper bound for a single record, mirroring Zeal's guard against corrupt indexes.
const MAX_RECORD_BLOCKS: u64 = 64 * 1024 * 1024 / TAR_BLOCK;

/// Parse a `<gen> <offset> <blockCount>` hash string from `tarindex.hash`.
pub fn parse_hash(hash: &str) -> Option<(u64, u64)> {
    let fields: Vec<&str> = hash.split(' ').collect();
    if fields.len() != 3 {
        return None;
    }
    let offset = fields[1].parse::<u64>().ok()?;
    let blocks = fields[2].parse::<u64>().ok()?;
    if blocks < 1 || blocks > MAX_RECORD_BLOCKS {
        return None;
    }
    Some((offset, blocks))
}

/// Read the file content stored at `offset`/`blocks` in the tarix archive.
pub fn read_entry(archive: &Path, offset: u64, blocks: u64) -> Result<Vec<u8>> {
    let raw_size = (blocks * TAR_BLOCK) as usize;
    let mut f = File::open(archive)
        .with_context(|| format!("opening archive {}", archive.display()))?;
    f.seek(SeekFrom::Start(offset))?;

    // DeflateDecoder speaks raw deflate, exactly what tarix stores per record.
    let mut decoder = DeflateDecoder::new(f);
    let mut tar = Vec::with_capacity(raw_size);
    decoder
        .by_ref()
        .take(raw_size as u64)
        .read_to_end(&mut tar)
        .with_context(|| format!("inflating tarix record at offset {offset}"))?;

    first_regular_entry(&tar)
        .with_context(|| format!("no regular file entry in tarix record at offset {offset}"))
}

/// ustar size field: octal ASCII at header bytes [124..136].
fn parse_octal(b: &[u8]) -> Option<u64> {
    let s = std::str::from_utf8(b).ok()?;
    let s = s.trim_matches(|c: char| c == ' ' || c == '\0');
    if s.is_empty() {
        return None;
    }
    u64::from_str_radix(s, 8).ok()
}

/// Walk tar headers, skipping GNU long-name (`L`) and PAX (`x`, `g`) blocks,
/// and return the data of the first regular file entry.
#[doc(hidden)] // exposed for integration tests only
pub fn first_regular_entry(tar: &[u8]) -> Option<Vec<u8>> {
    let mut off: usize = 0;
    while off + TAR_BLOCK as usize <= tar.len() {
        let h = &tar[off..off + TAR_BLOCK as usize];
        if h.iter().all(|&b| b == 0) {
            break; // end-of-archive
        }
        let typeflag = h[156];
        let size = parse_octal(&h[124..136])? as usize;
        let data_start = off + TAR_BLOCK as usize;
        match typeflag {
            b'0' | 0 => {
                let end = data_start + size;
                return tar.get(data_start..end).map(|v| v.to_vec());
            }
            b'L' | b'x' | b'g' => {
                off = data_start + size.div_ceil(TAR_BLOCK as usize) * TAR_BLOCK as usize;
            }
            _ => break,
        }
    }
    None
}

