//! Integration tests for the Streamable HTTP transport (`--http` mode).
//!
//! Spawns the server binary with `--http 127.0.0.1:<free-port>` and connects
//! via rmcp's reqwest-based streamable HTTP client.

use rmcp::service::{RoleClient, RunningService};
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::ServiceExt;
use std::path::PathBuf;
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::process::{Child, Command};

const READY_TIMEOUT: Duration = Duration::from_secs(10);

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

/// Spawn `zeal-docs-mcp --http <addr>` and wait until the port accepts connections.
async fn spawn_http_server(token: Option<&str>) -> (Child, String) {
    // Reserve a free port by binding and releasing it again.
    let port = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("reserve port")
        .local_addr()
        .unwrap()
        .port();

    let mut cmd = Command::new(env!("CARGO_BIN_EXE_zeal-docs-mcp"));
    cmd.arg(docset_root())
        .arg("--http")
        .arg(format!("127.0.0.1:{port}"))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null());
    match token {
        Some(t) => {
            cmd.env("ZEAL_MCP_TOKEN", t);
        }
        None => {
            cmd.env_remove("ZEAL_MCP_TOKEN");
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

    (child, format!("http://127.0.0.1:{port}/mcp"))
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

#[tokio::test]
async fn http_session_without_auth() {
    let (mut child, url) = spawn_http_server(None).await;
    let client = connect(&url, None).await.expect("http handshake");

    let tools = client.list_tools(None).await.expect("tools/list").tools;
    let names: Vec<&str> = tools.iter().map(|t| t.name.as_ref()).collect();
    assert!(names.contains(&"list_docsets"), "got {names:?}");
    assert!(names.contains(&"search_docs"), "got {names:?}");
    assert!(names.contains(&"get_doc"), "got {names:?}");

    drop(client);
    child.kill().await.expect("kill server");
}

#[tokio::test]
async fn http_session_with_bearer_token() {
    let secret = "test-secret-token";
    let (mut child, url) = spawn_http_server(Some(secret)).await;

    // Wrong token must be rejected...
    let wrong = connect(&url, Some("nope")).await;
    assert!(wrong.is_err(), "handshake with wrong token should fail");

    // ...and the right token must work.
    let client = connect(&url, Some(secret)).await.expect("authorized handshake");
    let res = client
        .call_tool(rmcp::model::CallToolRequestParams::new("list_docsets"))
        .await
        .expect("tools/call list_docsets over http");
    assert!(!res.is_error.unwrap_or(false));

    drop(client);
    child.kill().await.expect("kill server");
}
