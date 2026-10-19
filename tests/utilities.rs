//! Unit tests for low-level helpers of the library (SQL escaping, Dash
//! path/value handling, percent decoding, tarix parsing). The helpers are
//! `#[doc(hidden)]` exports intended solely for this kind of testing.

use docset_mcp::docsets::{like_escape, percent_decode, strip_dash_wrappers};
use docset_mcp::tarix::{first_regular_entry, parse_hash};

#[test]
fn escaping() {
    assert_eq!(like_escape("foo%bar_ba\\z"), "foo\\%bar\\_ba\\\\z");
}

#[test]
fn dash_wrapper_stripping() {
    assert_eq!(
        strip_dash_wrappers("<dash_entry_menuDescription=impl%20Vec%20-%20Vec::set_len>doc.rust-lang.org/std/vec/struct.Vec.html"),
        "doc.rust-lang.org/std/vec/struct.Vec.html"
    );
    assert_eq!(
        strip_dash_wrappers("<dash_target=x><dash_content=y>nested.html"),
        "nested.html"
    );
    assert_eq!(strip_dash_wrappers("plain.html"), "plain.html");
    assert_eq!(strip_dash_wrappers("<unterminated"), "<unterminated");
}

#[test]
fn decoding() {
    assert_eq!(percent_decode("a%2Db"), "a-b");
    assert_eq!(percent_decode("plain"), "plain");
    assert_eq!(percent_decode("bad%zz%2"), "bad%zz%2");
}

#[test]
fn hash_parsing() {
    assert_eq!(parse_hash("3 327 2"), Some((327, 2)));
    assert_eq!(parse_hash("5 609 31513"), Some((609, 31513)));
    assert_eq!(parse_hash("junk"), None);
    assert_eq!(parse_hash("3 327 0"), None); // blocks < 1
    assert_eq!(parse_hash("3 327 999999999"), None); // exceeds cap
}

#[test]
fn tar_first_entry_skips_headers() {
    fn header(name: &str, size: usize, typeflag: u8) -> Vec<u8> {
        let mut h = vec![0u8; 512];
        h[..name.len()].copy_from_slice(name.as_bytes());
        let oct = format!("{size:011o}\0");
        h[124..124 + oct.len()].copy_from_slice(oct.as_bytes());
        h[156] = typeflag;
        h
    }
    let mut tar = header("x", 100, b'x'); // PAX header declaring 100 bytes
    tar.extend_from_slice(&[0u8; 512]); // PAX payload block (skipped by block math)
    let payload = b"hello world";
    tar.extend_from_slice(&header("f", payload.len(), b'0'));
    let mut block = vec![0u8; 512];
    block[..payload.len()].copy_from_slice(payload);
    tar.extend_from_slice(&block);

    assert_eq!(first_regular_entry(&tar).unwrap(), payload);
}
