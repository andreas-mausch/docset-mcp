//! Unit tests for section extraction, exercising the library's public
//! conversion entry point (`markdown_from_html`) exactly as get_doc does.

use docset_mcp::{markdown_from_html, section_from_fragment};

const PAGE: &str = r#"<html><body>
<section id="main-content"><h1>Struct Widget</h1><p>Intro prose.</p>
<section id="method.new" class="method"><h4>pub fn new()</h4><p>CREATES creates a widget.</p></section>
<section id="method.set_len" class="method"><h4>pub unsafe fn set_len</h4><p>SETS sets the length.</p><details><summary>Example</summary><p>EXAMPLE inside toggle</p></details></section>
<section id="trait-implementations-list"><h2>Traits</h2><p>TRAIT noise</p></section>
</section></body></html>"#;

/// Extract one section; the result is the full page when no anchor matches.
fn extract_markdown(html: &str, name: &str) -> String {
    markdown_from_html(html, Some(name))
}

#[test]
fn extract_section_promotes_past_summary_despite_chrome() {
    // rustdoc method summaries also carry badge spans after the id
    // section; the docblock body must still come along.
    let html = r#"<body>
<details><summary><section id="method.a"><h4>fn a()</h4></section><span class="stable">1.0.0</span></summary><div class="docblock"><p>AAA body with examples</p></div></details>
<details><summary><section id="method.b"><h4>fn b()</h4></section></summary><div class="docblock"><p>BBB body</p></div></details>
</body>"#;
    let s = extract_markdown(html, "method.a");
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

#[test]
fn extracts_rustdoc_style_section() {
    let s = extract_markdown(PAGE, "method.set_len");
    assert!(s.contains("SETS") && s.contains("EXAMPLE inside toggle"));
    assert!(!s.contains("CREATES"), "previous section leaked");
    assert!(!s.contains("TRAIT"), "following section leaked");

    // Family guessing: bare name resolves to method.*
    let s = extract_markdown(PAGE, "new");
    assert!(s.contains("CREATES"));
    assert!(!s.contains("SETS"));
}

#[test]
fn extract_section_falls_back_to_full_page_without_anchor() {
    let s = extract_markdown(PAGE, "method.does_not_exist");
    assert!(
        s.contains("Intro prose") && s.contains("CREATES") && s.contains("SETS"),
        "expected the whole page: {s}"
    );
    let s = markdown_from_html("<p>no ids here</p>", Some("set_len"));
    assert!(s.contains("no ids here"));
}

#[test]
fn extract_section_ignores_scripts_and_comments() {
    let html = r#"<html><body>
<script>document.write('<section id="method.trap">SCRIPTTRAP</section>');</script>
<!-- <section id="method.trap">COMMENTTRAP</section> -->
<p>Body prose.</p>
</body></html>"#;
    // Only real elements have ids; raw text and comments never match,
    // and script content is dropped entirely.
    let s = extract_markdown(html, "method.trap");
    assert!(s.contains("Body prose"), "{s}");
    assert!(!s.contains("SCRIPTTRAP") && !s.contains("COMMENTTRAP"), "{s}");
}

#[test]
fn extract_section_normalizes_attribute_quirks() {
    // Unquoted and upper-case attribute forms parse to the same DOM.
    let html = r#"<body>
<section id=method.a><p>AA content</p></section>
<section ID="method.b"><p>BB content</p></section>
</body>"#;
    let a = extract_markdown(html, "method.a");
    assert!(a.contains("AA") && !a.contains("BB"));
    let b = extract_markdown(html, "method.b");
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
    let s = extract_markdown(html, "method.a");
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
    let s = extract_markdown(html, "method.a");
    assert!(s.contains("fn a()") && s.contains("AAA body"), "{s}");
    assert!(!s.contains("BBB"), "next method leaked: {s}");
}

#[test]
fn extract_section_matches_name_attribute_anchors() {
    // Qt/qdoc writes anchors as `<a name="setGeometry">`, not id; the
    // marker shares the parent with the following content, so the section
    // runs from the marker to the next marker.
    let qt = r#"<body>
<h1>QWidget</h1>
<a name="geometry-prop"></a><h2>geometry : QRect</h2><p>PREV_PROP is the widget rectangle.</p>
<a name="setGeometry"></a><h2>void setGeometry(int x, int y, int w, int h)</h2><p>SETGEOMETRY sets geometry.</p>
<a name="size"></a><h2>size : QSize</h2><p>NEXT_PROP is the widget size.</p>
</body>"#;
    let s = extract_markdown(qt, "setGeometry");
    assert!(s.contains("SETGEOMETRY"), "{s}");
    assert!(!s.contains("PREV_PROP"), "previous leaked: {s}");
    assert!(!s.contains("NEXT_PROP"), "next leaked: {s}");
}

#[test]
fn extract_section_empty_marker_promotes_to_host() {
    // Dash/texinfo inject an empty `<a class="dashAnchor" name>` marker at
    // the start of a `<dt>` term; the body is the following `<dd>`. The
    // empty anchor carries no content, so the section must start at the
    // `<dt>` host and run through the `<dd>` up to the next term.
    let html = r#"<body><dl>
<dt><a class="dashAnchor" name="//apple_ref/Builtin/alias"></a><a id="index-alias"></a><span><code>alias</code></span></dt>
<dd><p>ALIAS body text.</p></dd>
<dt><a class="dashAnchor" name="//apple_ref/Builtin/mapfile"></a><a id="index-mapfile"></a><span><code>mapfile</code></span></dt>
<dd><p>MAPFILE reads lines from standard input.</p></dd>
<dt><a class="dashAnchor" name="//apple_ref/Builtin/read"></a><a id="index-read"></a><span><code>read</code></span></dt>
<dd><p>READ body text.</p></dd>
</dl></body>"#;
    let s = extract_markdown(html, "//apple_ref/Builtin/mapfile");
    assert!(s.contains("MAPFILE"), "target missing: {s}");
    assert!(!s.contains("ALIAS"), "previous builtin leaked: {s}");
    assert!(!s.contains("READ"), "next builtin leaked: {s}");
}

#[test]
fn extract_section_exact_ids_with_punctuation() {
    // Javadoc-style anchors like foo() are matched verbatim.
    let html = r#"<body>
<section id="foo()"><p>FOO docs</p></section>
<section id="bar()"><p>BAR docs</p></section>
</body>"#;
    let s = extract_markdown(html, "foo()");
    assert!(s.contains("FOO") && !s.contains("BAR"));
}

#[test]
fn extract_section_empty_anchor_inside_heading_covers_body() {
    // doxygen nests the section anchor `<a class="anchor" id>` inside the
    // heading and keeps the body as the heading's following siblings. The
    // empty anchor carries no content, so the section must start at the
    // heading and run through the body up to the next heading.
    let html = r#"<body><div class="textblock">
<h1><a class="anchor" id="sec1"></a>First Section</h1>
<p>SEC1 body prose.</p>
<ul><li>SEC1 list item</li></ul>
<h1><a class="anchor" id="sec2"></a>Second Section</h1>
<p>SEC2 body prose.</p>
</div></body>"#;
    let s = extract_markdown(html, "sec1");
    assert!(s.contains("First Section"), "title missing: {s}");
    assert!(s.contains("SEC1 body prose"), "body missing: {s}");
    assert!(s.contains("SEC1 list item"), "list body missing: {s}");
    assert!(!s.contains("SEC2"), "next section leaked: {s}");
}

#[test]
fn extract_section_heading_cut_spans_levels() {
    // A section ends at the next heading of any level, not only the same one.
    let html = r#"<body>
<h2><a class="anchor" id="a"></a>Alpha</h2>
<p>ALPHA body</p>
<h3><a class="anchor" id="b"></a>Beta</h3>
<p>BETA body</p>
</body>"#;
    let s = extract_markdown(html, "a");
    assert!(s.contains("ALPHA body"), "own body missing: {s}");
    assert!(!s.contains("BETA body"), "sub-section leaked: {s}");
}
