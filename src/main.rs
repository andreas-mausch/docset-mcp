//! docset-mcp — MCP server exposing offline Zeal/Dash docsets.
//!
//! Tools:
//! * `list_docsets` — inventory of locally installed docsets
//! * `search_docs`  — name search within a docset index
//! * `get_doc`      — fetch one document as clean markdown
//!
//! Reads docsets read-only from `$DOCSET_MCP_ROOT` or Zeal's default
//! Linux location (`~/.local/share/Zeal/Zeal/docsets`).

mod docsets;
mod tarix;

use docsets::Docset;
use rmcp::{
    handler::server::wrapper::Parameters,
    model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig},
    schemars, tool, tool_handler, tool_router,
    transport::stdio,
    ServerHandler, ServiceExt,
};
use serde::Deserialize;
use std::path::PathBuf;

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct SearchParams {
    /// Docset to search, e.g. "rust", "python_3". See list_docsets.
    pub docset: String,
    /// Name (or name fragment) to look up. Search ranking: exact, then prefix, then substring.
    pub query: String,
    /// Maximum number of hits to return (default 20, max 100).
    #[serde(default)]
    pub limit: Option<usize>,
}

/// Upper bound for get_doc's max_chars: results larger than this overflow
/// typical model contexts, which makes agents re-request blindly (loop).
const MAX_DOC_CHARS: usize = 100_000;

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct GetDocParams {
    /// Docset the path belongs to, e.g. "rust".
    pub docset: String,
    /// Document path as returned by search_docs (URL fragment is stripped automatically).
    pub path: String,
    /// Maximum characters of markdown to return (default 40000, hard max 100000).
    #[serde(default)]
    pub max_chars: Option<usize>,
}

#[derive(Clone)]
struct DocsetServer {
    docsets: Vec<Docset>,
}

impl DocsetServer {
    fn resolve(&self, reference: &str) -> Result<&Docset, String> {
        Docset::find(&self.docsets, reference).ok_or_else(|| {
            format!(
                "docset '{reference}' not found. Installed: {:?}",
                self.docsets.iter().map(|d| &d.slug).collect::<Vec<_>>()
            )
        })
    }
}

fn ok(text: String) -> CallToolResult {
    CallToolResult::success(vec![ContentBlock::text(text)])
}

fn err(text: impl Into<String>) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(text.into())])
}

/// HTML elements dropped entirely (tag + content) during HTML -> markdown.
/// Script and style content would otherwise leak through as plain text;
/// the rest is UI chrome (forms, nav bars, copy buttons) with no
/// documentation value. `noscript` must be in this list with the default
/// `scripting_enabled(true)`: its raw-text children are skipped with the
/// element, while `scripting_enabled(false)` would re-parent them into the
/// body where they leak as prose.
const SKIP_TAGS: &[&str] = &[
    "script", "style", "noscript", "link", "meta", "iframe", "form", "button", "nav",
];

#[tool_router]
impl DocsetServer {
    #[tool(
        description = "List all locally installed offline documentation docsets (Zeal/Dash format). Returns slug, name, version and entry count. Call this first to discover which docsets are available."
    )]
    fn list_docsets(&self) -> CallToolResult {
        let infos: Vec<_> = self.docsets.iter().filter_map(|d| d.info().ok()).collect();
        ok(serde_json::to_string_pretty(&infos).unwrap_or_else(|_| "[]".into()))
    }

    #[tool(
        description = "Search an installed docset by symbol/page NAME (not full-text keywords). Returns a JSON array of {name, type, path}. Ranking: exact name matches, then prefix matches, then substring matches. Use the returned `path` values with get_doc to read the documentation."
    )]
    fn search_docs(&self, Parameters(p): Parameters<SearchParams>) -> CallToolResult {
        let docset = match self.resolve(&p.docset) {
            Ok(d) => d,
            Err(e) => return err(e),
        };
        match docset.search(&p.query, p.limit.unwrap_or(20)) {
            Ok(hits) => ok(serde_json::to_string_pretty(&hits).unwrap_or_default()),
            Err(e) => err(format!("search failed: {e:#}")),
        }
    }

    #[tool(
        description = "Fetch one document from an installed docset and return it as markdown. `path` must come from search_docs results. Long pages are truncated to `max_chars`."
    )]
    fn get_doc(&self, Parameters(p): Parameters<GetDocParams>) -> CallToolResult {
        let docset = match self.resolve(&p.docset) {
            Ok(d) => d,
            Err(e) => return err(e),
        };
        let bytes = match docset.content(&p.path) {
            Ok(b) => b,
            Err(e) => return err(format!("fetch failed: {e:#}")),
        };
        let raw = String::from_utf8_lossy(&bytes);
        let looks_html = p.path.contains(".htm") || raw.trim_start().starts_with('<');
        let text = if looks_html {
            htmd::HtmlToMarkdown::builder()
                .skip_tags(SKIP_TAGS.to_vec())
                .build()
                .convert(&raw)
                .unwrap_or_else(|_| raw.into_owned())
        } else {
            raw.into_owned()
        };

        let max = p.max_chars.unwrap_or(40_000).clamp(200, MAX_DOC_CHARS);
        let count = text.chars().count();
        if count > max {
            let cut: String = text.chars().take(max).collect();
            ok(format!(
                "{cut}\n\n[... truncated to {max} of {count} total chars; this cap is fixed, re-requesting with a larger max_chars will not return more]"
            ))
        } else {
            ok(text)
        }
    }
}

#[tool_handler]
impl ServerHandler for DocsetServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("docset-mcp", env!("CARGO_PKG_VERSION")))
    }
}

/// Serve offline Zeal/Dash docsets to AI assistants over MCP.
///
/// By default the server speaks stdio (spawned by the MCP client). Use
/// --http to run a long-lived Streamable HTTP server instead.
#[derive(clap::Parser)]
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
    use clap::Parser;
    let cli = Cli::parse();

    let root = cli
        .docset_root
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(docsets::root_from_env_or_default);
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
        Some(addr) => serve_http(docsets, &addr).await,
        None => {
            let service = DocsetServer { docsets }.serve(stdio()).await?;
            service.waiting().await?;
            Ok(())
        }
    }
}

/// Optional bearer-token middleware; active only when `DOCSET_MCP_TOKEN` is set.
async fn bearer_auth(
    axum::extract::State(token): axum::extract::State<Option<String>>,
    headers: axum::http::HeaderMap,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    if let Some(expected) = token.as_deref() {
        let want = format!("Bearer {expected}");
        let presented = headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok());
        if presented != Some(want.as_str()) {
            return axum::response::Response::builder()
                .status(axum::http::StatusCode::UNAUTHORIZED)
                .body(axum::body::Body::from("missing or invalid bearer token"))
                .expect("static response");
        }
    }
    next.run(req).await
}

async fn serve_http(docsets: Vec<Docset>, addr: &str) -> anyhow::Result<()> {
    use rmcp::transport::streamable_http_server::{
        session::local::LocalSessionManager, StreamableHttpServerConfig, StreamableHttpService,
    };

    let token = std::env::var("DOCSET_MCP_TOKEN").ok().filter(|t| !t.is_empty());
    let service: StreamableHttpService<DocsetServer, LocalSessionManager> = {
        let docsets = docsets.clone();
        StreamableHttpService::new(
            move || Ok(DocsetServer { docsets: docsets.clone() }),
            Default::default(),
            StreamableHttpServerConfig::default(),
        )
    };

    let app = axum::Router::new()
        .nest_service("/mcp", service)
        .layer(axum::middleware::from_fn_with_state(token, bearer_auth));

    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .map_err(|e| anyhow::anyhow!("cannot bind {addr}: {e}"))?;
    eprintln!(
        "docset-mcp: streamable HTTP on http://{addr}/mcp{}",
        if token_hint() { " (bearer auth enabled)" } else { "" }
    );
    axum::serve(listener, app)
        .await
        .map_err(|e| anyhow::anyhow!("http server error: {e}"))
}

fn token_hint() -> bool {
    std::env::var("DOCSET_MCP_TOKEN").is_ok_and(|t| !t.is_empty())
}
