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
use markup5ever_rcdom::{Handle, Node, NodeData};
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
    /// Optional section anchor within the page, e.g. "method.set_len".
    /// When omitted, a fragment in `path` (`#method.set_len` or Dash-style
    /// `#//dash_ref_1/Method/set_len/0`) targets the section on its own.
    /// Falls back to the full page when the target cannot be resolved.
    #[serde(default)]
    pub section: Option<String>,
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

/// Extract a section-target name from a document path's fragment.
/// Dash stores opaque fragments like `//dash_ref_156798/Method/set%5Flen/0`
/// (name is the component after the kind); plain HTML anchors
/// (`method.set_len`) pass through unchanged.
fn section_from_fragment(path: &str) -> Option<String> {
    let frag = path.split_once('#')?.1;
    if frag.is_empty() {
        return None;
    }
    let parts: Vec<&str> = frag.split('/').collect();
    let name = match parts.iter().position(|p| p.starts_with("dash_ref_")) {
        Some(i) => *parts.get(i + 2)?,
        None => frag,
    };
    let name = docsets::percent_decode(name);
    (!name.is_empty()).then_some(name)
}

/// Candidate HTML anchor ids for a section name, most specific first.
/// Names that already carry a family prefix (`method.set_len`) are used
/// verbatim.
fn anchor_candidates(name: &str) -> Vec<String> {
    if name.contains('.') {
        return vec![name.to_string()];
    }
    const FAMILIES: &[&str] = &[
        "method.",
        "tymethod.",
        "variant.",
        "structfield.",
        "associatedconstant.",
        "constant.",
        "type.",
        "trait.",
        "fn.",
    ];
    let mut v: Vec<String> = FAMILIES
        .iter()
        .map(|f| format!("{f}{name}"))
        .collect();
    v.push(name.to_string());
    v
}

/// Whether this element node carries `id` equal to `target`.
fn has_id(node: &Handle, target: &str) -> bool {
    match &node.data {
        NodeData::Element { attrs, .. } => attrs
            .borrow()
            .iter()
            .any(|a| &*a.name.local == "id" && &*a.value == target),
        _ => false,
    }
}

/// Tag name of an element node.
fn tag_of(node: &Handle) -> Option<&str> {
    match &node.data {
        NodeData::Element { name, .. } => Some(&*name.local),
        _ => None,
    }
}

/// Pre-order search for the element whose `id` equals `target`; returns its
/// parent and index within the parent's children. Comments, text and
/// raw-text (script/style) can never match — only real elements have ids.
fn find_by_id(node: &Handle, target: &str) -> Option<(Handle, usize)> {
    for (i, child) in node.children.borrow().iter().enumerate() {
        if has_id(child, target) {
            return Some((node.clone(), i));
        }
        if let Some(found) = find_by_id(child, target) {
            return Some(found);
        }
    }
    None
}

/// Upgrade the weak parent pointer of a node (the Cell is restored
/// immediately; rcdom trees are single-threaded).
fn parent_of(node: &Handle) -> Option<Handle> {
    let weak = node.parent.take();
    let parent = weak.as_ref().and_then(|w| w.upgrade());
    node.parent.set(weak);
    parent
}

/// Slice a parsed DOM down to the section addressed by `name`. If the
/// matching element sits inside a `<summary>` — a header wrapper per spec
/// (rustdoc nests the `id`-bearing section there while the body lives next
/// to it inside the parent `<details>`) — the selection starts at that
/// `<details>` instead. The section then runs from the selected element
/// through its following siblings up to the next `<section>` or the next
/// element of its own tag type, wrapped in a document node when more than
/// one element is taken. Returns `None` when no candidate anchor exists.
fn extract_section(tree: &Handle, name: &str) -> Option<Handle> {
    let (mut parent, mut idx) = anchor_candidates(name)
        .iter()
        .find_map(|cand| find_by_id(tree, cand))?;
    while tag_of(&parent) == Some("summary") {
        let Some(p) = parent_of(&parent) else { break };
        let Some(pi) = p
            .children
            .borrow()
            .iter()
            .position(|k| std::rc::Rc::ptr_eq(k, &parent))
        else {
            break;
        };
        parent = p;
        idx = pi;
    }
    let sel = parent.children.borrow()[idx].clone();
    let sel_tag = tag_of(&sel).unwrap_or("").to_owned();
    let children = parent.children.borrow();
    let mut cut = children.len();
    for (j, sib) in children.iter().enumerate().skip(idx + 1) {
        if let Some(tag) = tag_of(sib) {
            if tag == "section" || tag == sel_tag {
                cut = j;
                break;
            }
        }
    }
    let slice: Vec<Handle> = children[idx..cut].to_vec();
    if slice.len() == 1 {
        Some(slice.into_iter().next().expect("len checked"))
    } else {
        // Synthetic document node holding the slice; htmd walks documents
        // transparently, so the children render as one flow.
        let wrapper = Node::new(NodeData::Document);
        *wrapper.children.borrow_mut() = slice;
        Some(wrapper)
    }
}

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
        description = "Fetch one document (or a single section of it) from an installed docset and return it as markdown. `path` must come from search_docs results. If the docset targets a specific symbol via its path fragment (or via the explicit `section` parameter, e.g. \"method.set_len\"), only that section is returned for HTML pages; otherwise the whole page. Long results are truncated to `max_chars` (hard max 100000)."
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
        let converter = htmd::HtmlToMarkdown::builder()
            .skip_tags(SKIP_TAGS.to_vec())
            .build();
        let text = if looks_html {
            match converter.html_to_tree(&raw) {
                Ok(tree) => {
                    // Scope to a section when the caller or the path fragment
                    // asks for one; silently fall back to the full page.
                    let target = p
                        .section
                        .clone()
                        .or_else(|| section_from_fragment(&p.path));
                    let scoped = target.as_deref().and_then(|t| extract_section(&tree, t));
                    let source: &Handle = scoped.as_ref().unwrap_or(&tree);
                    converter.tree_to_markdown(source)
                }
                // html5ever only errors on I/O problems; serve the raw text.
                Err(_) => raw.into_owned(),
            }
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

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = r#"<html><body>
<section id="main-content"><h1>Struct Widget</h1><p>Intro prose.</p>
<section id="method.new" class="method"><h4>pub fn new()</h4><p>CREATES creates a widget.</p></section>
<section id="method.set_len" class="method"><h4>pub unsafe fn set_len</h4><p>SETS sets the length.</p><details><summary>Example</summary><p>EXAMPLE inside toggle</p></details></section>
<section id="trait-implementations-list"><h2>Traits</h2><p>TRAIT noise</p></section>
</section></body></html>"#;

    #[test]
    fn extract_section_promotes_past_summary_despite_chrome() {
        // rustdoc method summaries also carry badge spans after the id
        // section; the docblock body must still come along.
        let html = r#"<body>
<details><summary><section id="method.a"><h4>fn a()</h4></section><span class="stable">1.0.0</span></summary><div class="docblock"><p>AAA body with examples</p></div></details>
<details><summary><section id="method.b"><h4>fn b()</h4></section></summary><div class="docblock"><p>BBB body</p></div></details>
</body>"#;
        let s = extract_markdown(html, "method.a").unwrap();
        assert!(s.contains("AAA body with examples"), "{s}");
        assert!(!s.contains("BBB"), "next method leaked: {s}");
    }

    #[test]
    fn fragment_targets() {
        assert_eq!(
            section_from_fragment("struct.Vec.html#//dash_ref_156798/Method/set%5Flen/0").as_deref(),
            Some("set_len")
        );
        assert_eq!(
            section_from_fragment("page.html#method.set_len").as_deref(),
            Some("method.set_len")
        );
        assert_eq!(section_from_fragment("page.html"), None);
        assert_eq!(section_from_fragment("page.html#"), None);
    }

    /// Parse `html` and run section extraction, mirroring the get_doc flow.
    fn extract_markdown(html: &str, name: &str) -> Option<String> {
        let converter = htmd::HtmlToMarkdown::builder()
            .skip_tags(SKIP_TAGS.to_vec())
            .build();
        let tree = converter.html_to_tree(html).unwrap();
        extract_section(&tree, name).map(|node| converter.tree_to_markdown(&node))
    }

    #[test]
    fn extracts_rustdoc_style_section() {
        let s = extract_markdown(PAGE, "method.set_len").unwrap();
        assert!(s.contains("SETS") && s.contains("EXAMPLE inside toggle"));
        assert!(!s.contains("CREATES"), "previous section leaked");
        assert!(!s.contains("TRAIT"), "following section leaked");

        // Family guessing: bare name resolves to method.*
        let s = extract_markdown(PAGE, "new").unwrap();
        assert!(s.contains("CREATES"));
        assert!(!s.contains("SETS"));
    }

    #[test]
    fn extract_section_falls_back_without_anchor() {
        assert!(extract_markdown(PAGE, "method.does_not_exist").is_none());
        assert!(extract_markdown("<p>no ids here</p>", "set_len").is_none());
    }

    #[test]
    fn extract_section_ignores_scripts_and_comments() {
        let html = r#"<html><body>
<script>document.write('<section id="method.trap">SCRIPTTRAP</section>');</script>
<!-- <section id="method.trap">COMMENTTRAP</section> -->
<p>Body prose.</p>
</body></html>"#;
        // Only real elements have ids; raw text and comments never match.
        assert!(extract_markdown(html, "method.trap").is_none());
    }

    #[test]
    fn extract_section_normalizes_attribute_quirks() {
        // Unquoted and upper-case attribute forms parse to the same DOM.
        let html = r#"<body>
<section id=method.a><p>AA content</p></section>
<section ID="method.b"><p>BB content</p></section>
</body>"#;
        let a = extract_markdown(html, "method.a").unwrap();
        assert!(a.contains("AA") && !a.contains("BB"));
        let b = extract_markdown(html, "method.b").unwrap();
        assert!(b.contains("BB") && !b.contains("AA"));
    }

    #[test]
    fn extract_section_ascends_through_wrappers() {
        // rustdoc >= ~1.75 nests the id-bearing header inside a <summary>;
        // the method body lives next to it inside <details>.
        let html = r#"<body>
<details class="toggle method-toggle"><summary><section id="method.a"><h4>fn a()</h4></section></summary><div class="docblock"><p>AAA body</p></div></details>
<details class="toggle method-toggle"><summary><section id="method.b"><h4>fn b()</h4></section></summary><div class="docblock"><p>BBB body</p></div></details>
</body>"#;
        let s = extract_markdown(html, "method.a").unwrap();
        assert!(s.contains("fn a()") && s.contains("AAA body"), "{s}");
        assert!(!s.contains("BBB"), "next method leaked: {s}");
    }

    #[test]
    fn extract_section_skips_injected_dash_anchors() {
        // Dash generators inject empty <a> markers before the id section,
        // so the section is not literally the summary's only child.
        let html = r#"<body>
<details><summary><a class="dashAnchor" name="//dash_ref_1/Method/a/0"></a><section id="method.a"><h4>fn a()</h4></section></summary><div class="docblock"><p>AAA body</p></div></details>
<details><summary><a class="dashAnchor" name="//dash_ref_2/Method/b/0"></a><section id="method.b"><h4>fn b()</h4></section></summary><div class="docblock"><p>BBB body</p></div></details>
</body>"#;
        let s = extract_markdown(html, "method.a").unwrap();
        assert!(s.contains("fn a()") && s.contains("AAA body"), "{s}");
        assert!(!s.contains("BBB"), "next method leaked: {s}");
    }

    #[test]
    fn extract_section_exact_ids_with_punctuation() {
        // Javadoc-style anchors like foo() are matched verbatim.
        let html = r#"<body>
<section id="foo()"><p>FOO docs</p></section>
<section id="bar()"><p>BAR docs</p></section>
</body>"#;
        let s = extract_markdown(html, "foo()").unwrap();
        assert!(s.contains("FOO") && !s.contains("BAR"));
    }
}
