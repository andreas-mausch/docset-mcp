//! Integration tests for the Streamable HTTP transport (`--http` mode).
//!
//! Spawns the server binary with `--http 127.0.0.1:<free-port>` and connects
//! via rmcp's reqwest-based streamable HTTP client. Transport-level tests run
//! against `$DOCSET_MCP_ROOT` if set (fallback: fixture); the tool-content
//! test always uses the fixture docsets.

mod fixture;

use rmcp::model::CallToolRequestParams;
use rmcp::service::{RoleClient, RunningService};
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::ServiceExt;
use serde_json::json;
use std::path::PathBuf;
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::process::{Child, Command};

const READY_TIMEOUT: Duration = Duration::from_secs(10);

/// A spawned server that is killed when the guard goes out of scope — even on
/// panic, so a failing test cannot leak a process holding the harness pipes.
struct HttpServer {
    child: Child,
    url: String,
}

impl Drop for HttpServer {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
    }
}

/// Spawn `docset-mcp <root> --http <addr>` and wait until the port accepts connections.
async fn spawn_http_server(root: PathBuf, token: Option<&str>) -> HttpServer {
    // Reserve a free port by binding and releasing it again.
    let port = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("reserve port")
        .local_addr()
        .unwrap()
        .port();

    let mut cmd = Command::new(env!("CARGO_BIN_EXE_docset-mcp"));
    cmd.arg(root)
        .arg("--http")
        .arg(format!("127.0.0.1:{port}"))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null());
    match token {
        Some(t) => {
            cmd.env("DOCSET_MCP_TOKEN", t);
        }
        None => {
            cmd.env_remove("DOCSET_MCP_TOKEN");
        }
    }
    let child = cmd.spawn().expect("spawn server");

    let deadline = tokio::time::Instant::now() + READY_TIMEOUT;
    loop {
        match TcpStream::connect(("127.0.0.1", port)).await {
            Ok(_) => break,
            Err(_) if tokio::time::Instant::now() < deadline => {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            Err(e) => panic!("server did not come up on port {port}: {e}"),
        }
    }

    HttpServer {
        child,
        url: format!("http://127.0.0.1:{port}/mcp"),
    }
}

async fn connect(url: &str, token: Option<&str>) -> anyhow::Result<RunningService<RoleClient, ()>> {
    let mut config = StreamableHttpClientTransportConfig::with_uri(url);
    if let Some(t) = token {
        config = config.auth_header(t);
    }
    ().serve(StreamableHttpClientTransport::from_config(config))
        .await
        .map_err(anyhow::Error::from)
}

fn call_params(name: &'static str, args: serde_json::Value) -> CallToolRequestParams {
    CallToolRequestParams::new(name).with_arguments(args.as_object().unwrap().clone())
}

#[tokio::test]
async fn http_session_without_auth() {
    let server = spawn_http_server(fixture::test_root(), None).await;
    let client = connect(&server.url, None).await.expect("http handshake");

    let tools = client.list_tools(None).await.expect("tools/list").tools;
    let names: Vec<&str> = tools.iter().map(|t| t.name.as_ref()).collect();
    assert!(names.contains(&"list_docsets"), "got {names:?}");
    assert!(names.contains(&"search_docs"), "got {names:?}");
    assert!(names.contains(&"get_doc"), "got {names:?}");

    drop(client);
}

#[tokio::test]
async fn http_session_with_bearer_token() {
    let secret = "test-secret-token";
    let server = spawn_http_server(fixture::test_root(), Some(secret)).await;

    // Wrong token must be rejected...
    let wrong = connect(&server.url, Some("nope")).await;
    assert!(wrong.is_err(), "handshake with wrong token should fail");

    // ...and the right token must work.
    let client = connect(&server.url, Some(secret))
        .await
        .expect("authorized handshake");
    let res = client
        .call_tool(CallToolRequestParams::new("list_docsets"))
        .await
        .expect("tools/call list_docsets over http");
    assert!(!res.is_error.unwrap_or(false));

    drop(client);
}

#[tokio::test]
async fn http_tool_roundtrip() {
    // Fixture-pinned: asserts on known page content.
    let server = spawn_http_server(fixture::root().to_path_buf(), None).await;
    let client = connect(&server.url, None).await.expect("http handshake");

    let res = client
        .call_tool(call_params(
            "search_docs",
            json!({"docset": "example", "query": "Widget"}),
        ))
        .await
        .expect("search_docs over http");
    assert!(!res.is_error.unwrap_or(false), "search errored: {res:?}");
    let hits: Vec<serde_json::Value> = serde_json::from_str(
        &res.content
            .iter()
            .filter_map(|b| b.as_text().map(|t| t.text.as_str()))
            .collect::<String>(),
    )
    .expect("hits JSON");
    assert!(hits.iter().any(|h| h["name"] == "Widget"), "hits: {hits:?}");

    let res = client
        .call_tool(call_params(
            "get_doc",
            json!({"docset": "example", "path": "widget.html"}),
        ))
        .await
        .expect("get_doc over http");
    let text: String = res
        .content
        .iter()
        .filter_map(|b| b.as_text().map(|t| t.text.as_str()))
        .collect();
    assert!(
        text.contains("A widget is a small interactive component"),
        "unexpected page over http: {text}"
    );

    drop(client);
}
