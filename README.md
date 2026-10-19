# docset-mcp

Give your AI assistant **offline documentation lookup**.

`docset-mcp` is a [Model Context Protocol](https://modelcontextprotocol.io)
(MCP) server that serves the [Zeal](https://zealdocs.org) / Dash docsets already
installed on your machine. Instead of the assistant guessing an API from memory
— or pulling a doc page through a web search — it looks the real, version-pinned
documentation up locally and reads it.

Built in Rust on the official [`rmcp`](https://crates.io/crates/rmcp) SDK.
Single static binary, read-only, and it fetches nothing from the network.

## Quick start

```sh
cargo build --release          # -> target/release/docset-mcp
cargo test --release           # unit + integration tests
```

Then point your MCP client at the binary.

**OpenCode via stdio** (`opencode.jsonc`, V2 `mcp.servers` layout):

```jsonc
{
  "$schema": "https://opencode.ai/config.json",
  "mcp": {
    "servers": {
      "docsets": {
        "type": "local",
        "command": ["/ABSOLUTE/PATH/TO/docset-mcp"]
      }
    }
  }
}
```

**Claude Desktop / any stdio MCP client:**

```json
{
  "mcpServers": {
    "docsets": { "command": "/ABSOLUTE/PATH/TO/docset-mcp" }
  }
}
```

Try asking your assistant: *"What does `std::vec::Vec::set_len` do, according
to my local Rust docs?"*

## Transports

| Transport | When | Endpoint |
|---|---|---|
| **stdio** (default) | local MCP clients (OpenCode, Claude Desktop, …) | stdin/stdout of the spawned process |
| **Streamable HTTP** | long-running server, shared instance, remote clients | `http://ADDR/mcp` via `--http [ADDR]`, default `127.0.0.1:8000` |

```sh
docset-mcp --http                    # http://127.0.0.1:8000/mcp
docset-mcp --http 0.0.0.0:9000       # any interface (see caveat below)
DOCSET_MCP_TOKEN=secret docset-mcp --http
```

With `DOCSET_MCP_TOKEN` set, every request must carry
`Authorization: Bearer <token>`; without it the server answers `401`.

### OpenCode via HTTP

Start the server (optionally with auth), then register it as a **remote**
MCP server:

```sh
DOCSET_MCP_TOKEN=secret docset-mcp --http
opencode mcp add docsets --global --url http://127.0.0.1:8000/mcp
```

Or configure it by hand (`opencode.jsonc`). Since this server uses a bearer
header instead of OAuth, disable OAuth and reference the token via
`{env:...}` — never write the secret into the file:

```jsonc
{
  "$schema": "https://opencode.ai/config.json",
  "mcp": {
    "servers": {
      "docsets": {
        "type": "remote",
        "url": "http://127.0.0.1:8000/mcp",
        "oauth": false,
        "headers": {
          "Authorization": "Bearer {env:DOCSET_MCP_TOKEN}"
        }
      }
    }
  }
}
```

Without `DOCSET_MCP_TOKEN` the server needs no `oauth`/`headers` fields —
`type` and `url` are enough. Verify with `opencode mcp list` (expect
`✓ docsets  connected`).

### Poke it with curl

Quick smoke test without any MCP client. Streamable HTTP responses arrive as
SSE-framed JSON-RPC, so `Accept` must list both media types:

```sh
DOCSET_MCP_TOKEN=secret docset-mcp --http &

curl -s -X POST http://127.0.0.1:8000/mcp \
  -H 'Content-Type: application/json' \
  -H 'Accept: application/json, text/event-stream' \
  -H 'Authorization: Bearer secret' \
  -d '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{
        "protocolVersion":"2025-03-26","capabilities":{},
        "clientInfo":{"name":"curl","version":"0"}}}'
```

Response (SSE envelope):

```text
data: {"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-03-26",
  "capabilities":{"tools":{}},"serverInfo":{"name":"docset-mcp","version":"0.1.0"}}}
```

Dropping the `Authorization` header must yield `401`:

```sh
curl -s -o /dev/null -w '%{http_code}\n' -X POST http://127.0.0.1:8000/mcp \
  -H 'Content-Type: application/json' \
  -H 'Accept: application/json, text/event-stream' -d '{}'
# -> 401
```

> **Caveat:** the HTTP mode is built for loopback use. Host-header validation
> only accepts `localhost`/`127.0.0.1`/`::1` (rmcp defaults), so binding to
> `0.0.0.0` works only for requests that address it as localhost. Real
> network exposure should additionally run behind a TLS-terminating proxy.


## How it works

The assistant discovers three tools:

| Tool | What it does |
|---|---|
| `list_docsets` | Shows which docsets are installed (slug, name, version, entry count) |
| `search_docs` | Finds symbols/pages by name in one docset, returns `{name, type, path}` |
| `get_doc` | Returns one page as clean markdown (scripts and styles stripped) |

Typical flow: `list_docsets` → `search_docs` → `get_doc`.

**One important habit:** docset indexes map *names* to pages, not prose.
Search for qualified identifiers like `std::vec::Vec` or `QPushButton::click`,
not for phrases like "how to resize a vector".

### Where docsets come from

The server reads — never writes — docsets from, in order of precedence:

1. the first command-line argument, if given
2. `$DOCSET_MCP_ROOT`, if set
3. Zeal's default location on Linux: `~/.local/share/Zeal/Zeal/docsets`
   (note the doubled capitalized `Zeal/Zeal` — that is Qt's layout)

Both docset storage formats are supported:

* **classic** — plain HTML under `Contents/Resources/Documents/`
* **tarix** — newer Zeal downloads pack pages into `tarix.tgz`
  (one raw-deflate record per file), indexed by `tarixIndex.db`

The reported `version` comes from the docset's `Info.plist` when it declares
one, otherwise from Zeal's `meta.json` written beside the bundle — which
carries the upstream `version` (older feeds a `revision`). Docsets that
record neither report an empty version.

### Section targeting and anchors

When a `search_docs` path carries a `#`-fragment (or you pass `get_doc`'s
`section` parameter), the page is parsed into a real DOM and sliced down to
the matching anchor instead of returning the whole file. Anchor lookup is
generator-agnostic — there is no standard below `searchIndex(name, type,
path)`, so several schemes are handled:

| Anchor form | Example | Written by |
|---|---|---|
| `id="…"` | `id="method.set_len"`, javadoc `id="foo()"` | rustdoc, Sphinx/PHP, javadoc, doxygen hashes |
| `name="…"` | `<a name="setGeometry">` | Qt/qdoc |
| empty `<a name>` marker | `<a class="dashAnchor" name="//apple_ref/Builtin/mapfile">` | Dash/Zeal/Apple ref injection |
| empty `<a id>` inside a heading | `<h2><a class="anchor" id="…"></a> Title</h2>` | doxygen sections/groups |

Fragments are resolved before the lookup:

* plain anchors (`#method.set_len`) are matched verbatim;
* Dash opaque fragments (`#//dash_ref_156798/Method/set_len/0`) have the
  symbol extracted as the anchor name;
* Apple fragments (`#//apple_ref/Builtin/mapfile`) are additionally fed
  through verbatim, so they hit the injected `name` marker directly;
* a bare name (e.g. `new`) is family-guessed across the usual prefixes
  (`method.`, `fn.`, `type.`, `trait.`, `structfield.`, …) before falling
  back to the unprefixed form.

Selection boundaries adapt to the layout so a slice is exactly one entry:
a match inside a `<summary>` is promoted to its `<details>` (rustdoc's
header/body split), an empty `<a>` marker inside a `<dt>`/`<li>` is promoted
to that list item (term plus its following `<dd>` body — texinfo/Dash
definition lists), and an empty `<a class="anchor">` inside a heading is
promoted to the heading itself, so the section covers the heading plus the
body that follows it as its siblings and runs to the next heading (any level)
or next anchor (doxygen's scheme, where the anchor marks the heading). A plain
match otherwise runs to the next `<section>` or the next element of its own
tag. When nothing resolves, `get_doc` gracefully falls back to the whole page.

## Project layout

```
src/main.rs      MCP server, tool definitions, HTML -> markdown
src/docsets.rs   docset discovery, index search, content lookup
src/tarix.rs     reader for the tarix archive format
tests/           integration tests: real MCP client driving the binary
```

The integration tests spawn the compiled binary through `rmcp`'s own client
over stdio and HTTP and run full sessions (handshake, tool listing, tool
calls) against a **self-generated fixture docset** (`tests/fixture/`): one
classic and one tarix docset, built into a temp directory at test time —
no binary blobs in git, no dependence on locally installed docsets.
Set `DOCSET_MCP_ROOT` to additionally run the transport-generic tests
against your real docsets.

## Status

v0.1.0 — end-to-end tested against the Rust docset (72k entries, tarix-packed),
on both transports (stdio and HTTP incl. bearer auth).

### Docsets tested against real installs

Verified on Zeal docsets installed locally (October 2026). "Exact" means a
section request returns just that symbol; "page-per-symbol" means the index
already maps each name to its own file, so whole-page returns are correct;
"harmless fallback" means the anchor can't be resolved and the full page is
returned (still useful, just not scoped).

| Docset | Version | Generator | Section behaviour |
|---|---|---|---|
| Rust | 1.97.1 | rustdoc (tarix) | exact (`#//dash_ref…/Method/name/i` → `id="method.name"`, `<summary>`→`<details>` promotion) |
| Bash | 9 (rev) | texinfo + Dash markers (tarix) | exact via `name` anchors (`#//apple_ref/Builtin/name`, empty `<a>`→`<dt>` host promotion) |
| Kotlin | 1.9.20 | Dokka | page-per-symbol exact |
| PostgreSQL | 18.4 | Sphinx | page-per-symbol exact |
| fish | 3.3.1 | — | harmless full-page fallback |
| Git Cheatsheet | 1.0.14 | — | harmless full-page fallback |
| SQLite.org | 3.53.3 | custom HTML | full page; its div-based nav chrome leaks a few lines into every page (accepted, no heuristic added) |
| FFmpeg | 4.0 | doxygen | one entry per anchor: a member `<a id>` (sibling before `<h2 class="memtitle">`) scopes to its `div.memitem`; an `<a class="anchor">` inside a heading scopes to that heading plus its body (some members are simply large — e.g. `av_log`'s "referenced by" list) |
| Spring Boot | 2.2.1 | javadoc 8 (tarix) | detail-block scope: the empty `<a name="Foo--">` markers sit inside the wrapper `<li>`, so a slice is the whole "Constructor/Method Detail" block — all overloads together, the requested entry always included; only very large classes risk `max_chars` truncating mid-block |

Known limitations:

* a genuinely large single entry (e.g. FFmpeg `av_log`'s "referenced by"
  list) can exceed `max_chars` and be truncated — the slice is correctly one
  member/section, its body is simply huge
