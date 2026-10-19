//! docset-mcp — MCP server exposing offline Zeal/Dash docsets.
//!
//! Tools:
//! * `list_docsets` — inventory of locally installed docsets
//! * `search_docs`  — name search within a docset index
//! * `get_doc`      — fetch one document as clean markdown
//!
//! Reads docsets read-only from `$DOCSET_MCP_ROOT` or Zeal's default
//! Linux location (`~/.local/share/Zeal/Zeal/docsets`). The binary in
//! `main.rs` only parses CLI arguments and starts this library.

use markup5ever_rcdom::{Handle, Node, NodeData};
use rmcp::{
    handler::server::wrapper::Parameters,
    model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig},
    schemars, tool, tool_handler, tool_router,
    ServerHandler,
};
use serde::Deserialize;

pub mod docsets;
/// tarix archive reader. Internal; exposed (and doc-hidden) only so the
/// integration tests can exercise the low-level helpers directly.
#[doc(hidden)]
pub mod tarix;

pub use docsets::Docset;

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
pub struct DocsetServer {
    docsets: Vec<Docset>,
}

impl DocsetServer {
    pub fn new(docsets: Vec<Docset>) -> Self {
        Self { docsets }
    }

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
pub fn section_from_fragment(path: &str) -> Option<String> {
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

/// Convert documentation HTML to markdown, optionally scoped to the
/// section addressable under the anchor `section` (a full element id like
/// `method.set_len`, or a bare symbol name resolved by family guessing).
/// Falls back to the full page when no anchor matches; returns `html`
/// unchanged when parsing fails (html5ever only errors on I/O problems).
pub fn markdown_from_html(html: &str, section: Option<&str>) -> String {
    let converter = htmd::HtmlToMarkdown::builder()
        .skip_tags(SKIP_TAGS.to_vec())
        .build();
    match converter.html_to_tree(html) {
        Ok(tree) => {
            let scoped = section.and_then(|t| extract_section(&tree, t));
            converter.tree_to_markdown(scoped.as_ref().unwrap_or(&tree))
        }
        Err(_) => html.to_string(),
    }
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

/// Whether this element node carries `id` or `name` equal to `target`.
/// HTML anchors use both: `id` (rustdoc, doxygen) and `name` (Qt/qdoc
/// `<a name="setGeometry">`, Dash markers
/// `<a class="dashAnchor" name="//apple_ref/Builtin/mapfile">`).
fn has_anchor(node: &Handle, target: &str) -> bool {
    match &node.data {
        NodeData::Element { attrs, .. } => attrs.borrow().iter().any(|a| {
            ( &*a.name.local == "id" || &*a.name.local == "name") && &*a.value == target
        }),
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

/// Whether a node subtree renders to nothing: no element descendants and
/// only whitespace text (comments/raw-text are dropped by htmd anyway).
fn renders_empty(node: &Handle) -> bool {
    node.children.borrow().iter().all(|c| match &c.data {
        NodeData::Text { contents } => contents.borrow().trim().is_empty(),
        NodeData::Element { .. } => renders_empty(c),
        _ => true,
    })
}

/// An empty `<a name=…>`/`<a id=…>` position marker (Dash/Qt inject
/// these): an anchor element with no rendered content of its own.
fn is_empty_anchor(node: &Handle) -> bool {
    tag_of(node) == Some("a") && renders_empty(node)
}

/// True for elements that act as a section container when an empty anchor
/// marker sits inside them: `<dt>`/`<li>` list items (texinfo/Dash place
/// the `<a name>` marker in the term while the body is a following `<dd>`).
fn is_marker_host(tag: &str) -> bool {
    matches!(tag, "dt" | "li")
}

/// Heading elements `h1`-`h6`. doxygen puts a section's empty
/// `<a class="anchor" id>` inside the heading and keeps the body as that
/// heading's following siblings, so a marker found here introduces the
/// section that starts at the heading.
fn is_heading(tag: &str) -> bool {
    matches!(tag, "h1" | "h2" | "h3" | "h4" | "h5" | "h6")
}

/// Pre-order search for the element whose `id` or `name` equals `target`;
/// returns its parent and index within the parent's children. Comments,
/// text and raw-text (script/style) can never match — only real elements
/// carry anchor attributes.
fn find_by_id(node: &Handle, target: &str) -> Option<(Handle, usize)> {
    for (i, child) in node.children.borrow().iter().enumerate() {
        if has_anchor(child, target) {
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
/// `<details>` instead. An empty `<a name/id>` position marker (Dash/Qt)
/// carries no content of its own, so the section is the block the marker
/// introduces rather than the marker itself: it widens to a host `<dt>`/`<li>`
/// (term plus the body that follows) or, for doxygen's `<a class="anchor">`
/// nested inside a heading, to that heading so the body — which lives in the
/// heading's following siblings — is included and the cut falls on the next
/// heading or anchor. Otherwise the section runs from the selected element
/// through its following siblings up to the next `<section>` or the next
/// element of its own tag type, wrapped in a document node when more than one
/// element is taken. Returns `None` when no candidate anchor exists.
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
    // Empty `<a>` marker: the anchor itself renders nothing, so widen the
    // selection to the block it names. Two host shapes:
    //   * `<dt>`/`<li>` (texinfo/Dash): the marker sits in the term while the
    //     body is a following `<dd>` sibling;
    //   * a heading (doxygen `<a class="anchor" id>` inside `<h*>`): the body
    //     lives in the heading's following siblings, and the section boundary
    //     is the next heading (any level) or the next anchor marker, not the
    //     marker's own tag.
    let empty_marker = is_empty_anchor(&parent.children.borrow()[idx]);
    let host_tag = tag_of(&parent).unwrap_or("").to_owned();
    let mut cut_at_heading = false;
    if empty_marker
        && (is_marker_host(&host_tag) || is_heading(&host_tag))
        && let Some(p) = parent_of(&parent)
    {
        let pi = p
            .children
            .borrow()
            .iter()
            .position(|k| std::rc::Rc::ptr_eq(k, &parent));
        if let Some(pi) = pi {
            parent = p;
            idx = pi;
            cut_at_heading = is_heading(&host_tag);
        }
    }
    let sel = parent.children.borrow()[idx].clone();
    let sel_tag = tag_of(&sel).unwrap_or("").to_owned();
    let children = parent.children.borrow();
    let mut cut = children.len();
    for (j, sib) in children.iter().enumerate().skip(idx + 1) {
        if let Some(tag) = tag_of(sib) {
            if tag == "section"
                || tag == sel_tag
                || (cut_at_heading && (is_heading(tag) || (tag == "a" && is_empty_anchor(sib))))
            {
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
        let fragment = section_from_fragment(&p.path);
        let target = p.section.as_deref().or(fragment.as_deref());
        let text = if looks_html {
            markdown_from_html(&raw, target)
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

/// Serve the docset tools over Streamable HTTP at `/mcp` on `addr`.
pub async fn serve_http(docsets: Vec<Docset>, addr: &str) -> anyhow::Result<()> {
    use rmcp::transport::streamable_http_server::{
        session::local::LocalSessionManager, StreamableHttpServerConfig, StreamableHttpService,
    };

    let token = std::env::var("DOCSET_MCP_TOKEN").ok().filter(|t| !t.is_empty());
    let service: StreamableHttpService<DocsetServer, LocalSessionManager> = {
        let docsets = docsets.clone();
        StreamableHttpService::new(
            move || Ok(DocsetServer::new(docsets.clone())),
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
