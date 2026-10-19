//! CLI entry point: parse arguments and start the docset MCP server
//! (stdio by default, Streamable HTTP with --http). All logic lives in
//! the `docset_mcp` library crate.

use clap::Parser;
use docset_mcp::{Docset, DocsetServer};
use rmcp::{transport::stdio, ServiceExt};
use std::path::PathBuf;

/// Serve offline Zeal/Dash docsets to AI assistants over MCP.
///
/// By default the server speaks stdio (spawned by the MCP client). Use
/// --http to run a long-lived Streamable HTTP server instead.
#[derive(Parser)]
#[command(name = "docset-mcp", version, about)]
struct Cli {
    /// Docset root directory.
    /// Falls back to $DOCSET_MCP_ROOT, then Zeal's default location
    /// (~/.local/share/Zeal/Zeal/docsets).
    #[arg(value_name = "DOCSET_ROOT", env = "DOCSET_MCP_ROOT")]
    docset_root: Option<PathBuf>,

    /// Serve Streamable HTTP on ADDR instead of stdio.
    /// Without a value: 127.0.0.1:8000. Requires Authorization: Bearer
    /// <DOCSET_MCP_TOKEN> on every request when DOCSET_MCP_TOKEN is set.
    #[arg(
        long,
        value_name = "ADDR",
        num_args = 0..=1,
        default_missing_value = "127.0.0.1:8000"
    )]
    http: Option<String>,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();

    let root = cli
        .docset_root
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(docset_mcp::docsets::root_from_env_or_default);
    let docsets = Docset::scan_all(&root);
    eprintln!(
        "docset-mcp: {} docset(s) in {}",
        docsets.len(),
        root.display()
    );
    if docsets.is_empty() {
        eprintln!(
            "hint: install docsets via Zeal, or set DOCSET_MCP_ROOT / pass the directory as first argument"
        );
    }

    match cli.http {
        Some(addr) => docset_mcp::serve_http(docsets, &addr).await,
        None => {
            let service = DocsetServer::new(docsets).serve(stdio()).await?;
            service.waiting().await?;
            Ok(())
        }
    }
}
