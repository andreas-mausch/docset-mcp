//! Integration tests: spawn the compiled server binary and drive a real MCP
//! session over stdio using the official rmcp client.
//!
//! By default the tests run against a self-generated fixture docset (see
//! `tests/fixture/`), one classic and one tarix docset. Set
//! `DOCSET_MCP_ROOT` to point the same suite at real docsets instead.

mod fixture;

use rmcp::model::{CallToolRequestParams, CallToolResult, ContentBlock};
use rmcp::service::{Peer, RoleClient, RunningService};
use rmcp::transport::{ConfigureCommandExt, TokioChildProcess};
use rmcp::ServiceExt;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::time::Duration;
use tokio::process::Command;

const SESSION_TIMEOUT: Duration = Duration::from_secs(120);

fn server_binary() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_docset-mcp"))
}

async fn connect_at(root: PathBuf) -> RunningService<RoleClient, ()> {
    ().serve(
        TokioChildProcess::new(Command::new(server_binary()).configure(move |cmd| {
            cmd.arg(root);
        }))
        .expect("spawn server"),
    )
    .await
    .expect("initialize")
}

/// Extract the concatenated text content of a tool result.
fn result_text(res: &CallToolResult) -> String {
    res.content
        .iter()
        .filter_map(|b| match b {
            ContentBlock::Text(t) => Some(t.text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn is_error(res: &CallToolResult) -> bool {
    res.is_error.unwrap_or(false)
}

async fn call(peer: &Peer<RoleClient>, name: &str, args: Value) -> CallToolResult {
    let mut params = CallToolRequestParams::new(name.to_string());
    if args.as_object().is_some() {
        params = params.with_arguments(args.as_object().unwrap().clone());
    }
    peer.call_tool(params)
        .await
        .unwrap_or_else(|e| panic!("tools/call {name} failed: {e}"))
}

/// Parse the JSON payload of a tool result.
fn result_json(res: &CallToolResult) -> Value {
    assert!(!is_error(res), "tool errored: {}", result_text(res));
    serde_json::from_str(&result_text(res)).expect("valid JSON result")
}

/// Spawn a fresh server per test so session state is fully isolated.
async fn with_session<F, Fut>(f: F)
where
    F: FnOnce(Peer<RoleClient>) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    with_session_at(fixture::test_root(), f).await;
}

/// Like [`with_session`], but pinned to a specific docset root.
async fn with_session_at<F, Fut>(root: PathBuf, f: F)
where
    F: FnOnce(Peer<RoleClient>) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let running = connect_at(root).await;
    let body = f(running.peer().clone());
    tokio::time::timeout(SESSION_TIMEOUT, body)
        .await
        .expect("session timed out");
}

#[tokio::test]
async fn handshake_advertises_three_tools() {
    with_session(|peer| async move {
        let tools = peer.list_tools(None).await.expect("tools/list").tools;
        let names: Vec<&str> = tools.iter().map(|t| t.name.as_ref()).collect();
        assert!(names.contains(&"list_docsets"), "got {names:?}");
        assert!(names.contains(&"search_docs"), "got {names:?}");
        assert!(names.contains(&"get_doc"), "got {names:?}");
    })
    .await;
}

#[tokio::test]
async fn list_docsets_returns_inventory() {
    with_session(|peer| async move {
        let res = call(&peer, "list_docsets", json!({})).await;
        let docsets = result_json(&res);
        let docsets = docsets.as_array().expect("inventory is a JSON array");
        for d in docsets {
            assert!(d["slug"].is_string(), "entry missing slug: {d}");
            assert!(d["name"].is_string(), "entry missing name: {d}");
            assert!(d["entries"].is_number(), "entry missing entries: {d}");
            assert!(d["storage"].is_string(), "entry missing storage: {d}");
        }
        eprintln!("inventory: {} docset(s)", docsets.len());
    })
    .await;
}

#[tokio::test]
async fn unknown_docset_reports_error_result() {
    with_session(|peer| async move {
        let res = call(
            &peer,
            "search_docs",
            json!({"docset": "definitely-not-installed", "query": "x"}),
        )
        .await;
        assert!(is_error(&res), "expected isError for unknown docset");
        assert!(
            result_text(&res).contains("not found"),
            "unexpected message: {}",
            result_text(&res)
        );
    })
    .await;
}

#[tokio::test]
async fn search_ranks_exact_before_prefix_before_substring() {
    with_session_at(fixture::root().to_path_buf(), |peer| async move {
        let res = call(&peer, "search_docs", json!({"docset": "example", "query": "Widget"})).await;
        let hits = result_json(&res);
        let hits = hits.as_array().unwrap();
        let names: Vec<&str> = hits.iter().map(|h| h["name"].as_str().unwrap()).collect();
        assert_eq!(
            names,
            [
                "Widget",
                "Widget (dash)",
                "Widget (rustdoc)",
                "Widget::fancy",
                "Widget::get",
                "Widget::new",
                "Widget::set"
            ],
            "unexpected ranking: {names:?}"
        );
    })
    .await;
}

#[tokio::test]
async fn classic_roundtrip_search_then_get_doc() {
    with_session_at(fixture::root().to_path_buf(), |peer| async move {
        let res = call(
            &peer,
            "search_docs",
            json!({"docset": "example", "query": "Widget", "limit": 5}),
        )
        .await;
        let hits = result_json(&res);
        let hit = &hits[0];
        assert_eq!(hit["name"], "Widget");
        assert_eq!(hit["type"], "Class");
        assert_eq!(hit["path"], "widget.html");

        let doc = call(
            &peer,
            "get_doc",
            json!({"docset": "example", "path": hit["path"]}),
        )
        .await;
        assert!(!is_error(&doc), "get_doc errored: {}", result_text(&doc));
        let text = result_text(&doc);
        assert!(
            text.contains("A widget is a small interactive component"),
            "page content missing: {text}"
        );
        assert!(!text.contains("NOISE"), "script content leaked into markdown");
        assert!(!text.contains("Enable JavaScript"), "noscript content leaked");
        assert!(!text.contains("Sidebar Junk"), "nav content leaked");
        assert!(!text.contains("Copy item path"), "button content leaked");
        assert!(!text.contains("stylesheet"), "link tag leaked");
    })
    .await;
}

#[tokio::test]
async fn get_doc_strips_dash_path_wrappers() {
    with_session_at(fixture::root().to_path_buf(), |peer| async move {
        // Real Dash/Zeal docsets prefix indexed paths with
        // "<dash_entry_menuDescription=…>"; the wrapper must be ignored.
        let res = call(
            &peer,
            "get_doc",
            json!({
                "docset": "example",
                "path": "<dash_entry_menuDescription=impl%20Widget%20-%20Widget::fancy>widget.html#fancy"
            }),
        )
        .await;
        assert!(!is_error(&res), "dash-wrapped path rejected: {}", result_text(&res));
        assert!(
            result_text(&res).contains("A widget is a small interactive component"),
            "unexpected content: {}",
            result_text(&res)
        );
    })
    .await;
}

#[tokio::test]
async fn get_doc_strips_url_fragments() {
    with_session_at(fixture::root().to_path_buf(), |peer| async move {
        let res = call(
            &peer,
            "get_doc",
            json!({"docset": "example", "path": "widget.html#get"}),
        )
        .await;
        assert!(!is_error(&res), "fragment path rejected: {}", result_text(&res));
        assert!(
            result_text(&res).contains("Widget::get"),
            "unexpected content: {}",
            result_text(&res)
        );
    })
    .await;
}

#[tokio::test]
async fn get_doc_honors_max_chars() {
    with_session_at(fixture::root().to_path_buf(), |peer| async move {
        let res = call(
            &peer,
            "get_doc",
            json!({"docset": "example", "path": "widget.html", "max_chars": 200}),
        )
        .await;
        assert!(!is_error(&res), "get_doc errored: {}", result_text(&res));
        let text = result_text(&res);
        assert!(
            text.chars().count() <= 200 + 200, // truncation marker headroom
            "max_chars not honored: {} chars",
            text.chars().count()
        );
        assert!(text.contains("truncated"), "missing truncation marker");
    })
    .await;
}

#[tokio::test]
async fn get_doc_resolves_dash_fragment_to_section() {
    with_session_at(fixture::root().to_path_buf(), |peer| async move {
        // Dash fragment #//dash_ref_42/Method/fancy/0 -> rustdoc anchor
        // "method.fancy": the result must contain only that section.
        let res = call(
            &peer,
            "get_doc",
            json!({"docset": "example", "path": "rustdoc_like.html#//dash_ref_42/Method/fancy/0"}),
        )
        .await;
        assert!(!is_error(&res), "fragment get_doc errored: {}", result_text(&res));
        let text = result_text(&res);
        assert!(text.contains("FANCINESS"), "target section missing: {text}");
        assert!(text.contains("Widget::fancy"), "details content missing: {text}");
        assert!(!text.contains("NEWBERRY"), "sibling section leaked");
        assert!(!text.contains("TRAITNOISE"), "following section leaked");
    })
    .await;
}

#[tokio::test]
async fn get_doc_explicit_section_param() {
    with_session_at(fixture::root().to_path_buf(), |peer| async move {
        let res = call(
            &peer,
            "get_doc",
            json!({"docset": "example", "path": "rustdoc_like.html", "section": "new"}),
        )
        .await;
        assert!(!is_error(&res), "section get_doc errored: {}", result_text(&res));
        let text = result_text(&res);
        assert!(text.contains("NEWBERRY"), "target section missing: {text}");
        assert!(!text.contains("FANCINESS"), "sibling section leaked");
    })
    .await;
}

#[tokio::test]
async fn get_doc_falls_back_when_anchor_unknown() {
    with_session_at(fixture::root().to_path_buf(), |peer| async move {
        let res = call(
            &peer,
            "get_doc",
            json!({"docset": "example", "path": "rustdoc_like.html#method.nope"}),
        )
        .await;
        assert!(!is_error(&res), "errored instead of falling back: {}", result_text(&res));
        let text = result_text(&res);
        // Full page fallback contains everything.
        assert!(text.contains("Intro prose") && text.contains("FANCINESS"));
    })
    .await;
}

#[tokio::test]
async fn get_doc_clamps_oversized_max_chars() {
    // A model requesting megabytes must not get a context-blowing result
    // (that caused an agent retry loop in practice).
    with_session_at(fixture::root().to_path_buf(), |peer| async move {
        let big = "<p>lorem ipsum dolor sit amet</p>".repeat(20_000);
        std::fs::write(fixture::classic_documents_dir().join("big.html"), &big)
            .expect("write big page");

        let res = call(
            &peer,
            "get_doc",
            json!({"docset": "example", "path": "big.html", "max_chars": 3_000_000}),
        )
        .await;
        assert!(!is_error(&res), "get_doc errored: {}", result_text(&res));
        let text = result_text(&res);
        assert!(
            text.chars().count() <= 100_000 + 200,
            "clamp not enforced: {} chars",
            text.chars().count()
        );
        assert!(
            text.contains("truncated to 100000"),
            "missing clamp notice: {text}"
        );
    })
    .await;
}

#[tokio::test]
async fn tarix_roundtrip_with_percent_encoded_index_paths() {
    with_session_at(fixture::root().to_path_buf(), |peer| async move {
        // The tarix fixture indexes `std%2Dvec.html` while the file inside
        // the archive is stored decoded as `std-vec.html`; the fetch must
        // transparently percent-decode.
        let res = call(&peer, "search_docs", json!({"docset": "example-tarix", "query": "std"})).await;
        let hits = result_json(&res);
        let hit = hits
            .as_array()
            .unwrap()
            .iter()
            .find(|h| h["name"] == "std::vec")
            .expect("std::vec hit present");
        assert_eq!(hit["path"], "std%2Dvec.html");

        let doc = call(
            &peer,
            "get_doc",
            json!({"docset": "example-tarix", "path": hit["path"]}),
        )
        .await;
        assert!(!is_error(&doc), "tarix get_doc errored: {}", result_text(&doc));
        assert!(
            result_text(&doc).contains("std::vec"),
            "unexpected content: {}",
            result_text(&res)
        );
    })
    .await;
}

#[tokio::test]
async fn both_storage_layouts_are_reported() {
    with_session_at(fixture::root().to_path_buf(), |peer| async move {
        let res = call(&peer, "list_docsets", json!({})).await;
        let docsets = result_json(&res);
        let storage_of = |slug: &str| {
            docsets
                .as_array()
                .unwrap()
                .iter()
                .find(|d| d["slug"] == slug)
                .unwrap_or_else(|| panic!("docset '{slug}' missing from inventory"))
                ["storage"]
                .clone()
        };
        assert_eq!(storage_of("example"), "documents");
        assert_eq!(storage_of("example-tarix"), "tarix");
    })
    .await;
}
