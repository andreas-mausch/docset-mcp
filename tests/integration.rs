//! Integration tests: spawn the compiled server binary and drive a real MCP
//! session over stdio using the official rmcp client.
//!
//! Uses the Zeal docsets installed on this machine. Set `ZEAL_DOCSETS_PATH`
//! to override the search location. Tests that need a docset skip (with a
//! notice) when none is installed, so the suite stays green on bare CI.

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
    PathBuf::from(env!("CARGO_BIN_EXE_zeal-docs-mcp"))
}

fn docset_root() -> PathBuf {
    match std::env::var("ZEAL_DOCSETS_PATH") {
        Ok(p) if !p.is_empty() => PathBuf::from(p),
        _ => {
            let home = std::env::var("HOME").unwrap_or_else(|_| "/".into());
            PathBuf::from(home)
                .join(".local")
                .join("share")
                .join("Zeal")
                .join("Zeal")
                .join("docsets")
        }
    }
}

async fn connect() -> RunningService<RoleClient, ()> {
    let root = docset_root();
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

/// Spawn a fresh server per test so session state is fully isolated.
async fn with_session<F, Fut>(f: F)
where
    F: FnOnce(Peer<RoleClient>) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let running = connect().await;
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
        assert!(!is_error(&res), "list_docsets errored: {}", result_text(&res));
        let docsets: Vec<Value> =
            serde_json::from_str(&result_text(&res)).expect("valid JSON inventory");
        for d in &docsets {
            assert!(d["slug"].is_string(), "entry missing slug: {d}");
            assert!(d["entries"].is_number(), "entry missing entries: {d}");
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
async fn search_and_fetch_roundtrip() {
    with_session(|peer| async move {
        let inventory = call(&peer, "list_docsets", json!({})).await;
        let docsets: Vec<Value> =
            serde_json::from_str(&result_text(&inventory)).expect("inventory JSON");
        let Some(docset) = docsets.first().and_then(|d| d["slug"].as_str()) else {
            eprintln!("SKIP: no docset installed; set ZEAL_DOCSETS_PATH to enable");
            return;
        };

        // Prefix-style query: most docsets contain an index page.
        let res = call(
            &peer,
            "search_docs",
            json!({"docset": docset, "query": "a", "limit": 5}),
        )
        .await;
        assert!(!is_error(&res), "search errored: {}", result_text(&res));
        let hits: Vec<Value> =
            serde_json::from_str(&result_text(&res)).expect("hits JSON");
        assert!(!hits.is_empty(), "search 'a' in {docset} returned no hits");
        for hit in &hits {
            assert!(hit["name"].is_string() && hit["path"].is_string(), "bad hit: {hit}");
        }

        let path = hits[0]["path"].as_str().unwrap();
        let doc = call(
            &peer,
            "get_doc",
            json!({"docset": docset, "path": path, "max_chars": 2000}),
        )
        .await;
        assert!(!is_error(&doc), "get_doc({path}) errored: {}", result_text(&doc));
        let text = result_text(&doc);
        assert!(!text.is_empty(), "get_doc returned empty content");
        assert!(
            text.chars().count() <= 2000 + 64, // truncation marker headroom
            "max_chars not honored: {} chars",
            text.chars().count()
        );
    })
    .await;
}
