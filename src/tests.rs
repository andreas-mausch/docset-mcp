//! Unit tests for the section-extraction internals of the binary crate.
//! Declared from `main.rs` via `#[cfg(test)] mod tests;`.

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
