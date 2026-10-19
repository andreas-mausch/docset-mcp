# zeal-docs-mcp

Give your AI assistant **offline documentation lookup**.

`zeal-docs-mcp` is a [Model Context Protocol](https://modelcontextprotocol.io)
(MCP) server that serves the [Zeal](https://zealdocs.org) / Dash docsets already
installed on your machine. Instead of the assistant guessing an API from memory
— or pulling a doc page through a web search — it looks the real, version-pinned
documentation up locally and reads it.

Built in Rust on the official [`rmcp`](https://crates.io/crates/rmcp) SDK.
Single static binary, read-only, no network access.

## Quick start

```sh
cargo build --release          # -> target/release/zeal-docs-mcp
cargo test --release           # unit + integration tests
```

Then point your MCP client at the binary:

**OpenCode** (`opencode.json`):

```json
{
  "mcp": {
    "zeal-docs": {
      "type": "local",
      "command": ["/ABSOLUTE/PATH/TO/zeal-docs-mcp"]
    }
  }
}
```

**Claude Desktop / any stdio MCP client:**

```json
{
  "mcpServers": {
    "zeal-docs": { "command": "/ABSOLUTE/PATH/TO/zeal-docs-mcp" }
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
zeal-docs-mcp --http                    # http://127.0.0.1:8000/mcp
zeal-docs-mcp --http 0.0.0.0:9000       # any interface (see caveat below)
ZEAL_MCP_TOKEN=secret zeal-docs-mcp --http
```

With `ZEAL_MCP_TOKEN` set, every request must carry
`Authorization: Bearer <token>`; without it the server answers `401`.

> **Caveat:** the HTTP mode is built for loopback use. Host-header validation
> only accepts `localhost`/`127.0.0.1`/`::1` (rmcp defaults), so binding to
> `0.0.0.0` works only for requests that address it as localhost. Real
> network exposure should additionally run behind a TLS-terminating proxy.


## How it works

The assistant discovers three tools:

| Tool | What it does |
|---|---|
| `list_docsets` | Shows which docsets are installed (slug, name, entry count) |
| `search_docs` | Finds symbols/pages by name in one docset, returns `{name, type, path}` |
| `get_doc` | Returns one page as clean markdown (scripts and styles stripped) |

Typical flow: `list_docsets` → `search_docs` → `get_doc`.

**One important habit:** docset indexes map *names* to pages, not prose.
Search for qualified identifiers like `std::vec::Vec` or `QPushButton::click`,
not for phrases like "how to resize a vector".

### Where docsets come from

The server reads — never writes — docsets from, in order of precedence:

1. the first command-line argument, if given
2. `$ZEAL_DOCSETS_PATH`, if set
3. Zeal's default location on Linux: `~/.local/share/Zeal/Zeal/docsets`
   (note the doubled capitalized `Zeal/Zeal` — that is Qt's layout)

Both docset storage formats are supported:

* **classic** — plain HTML under `Contents/Resources/Documents/`
* **tarix** — newer Zeal downloads pack pages into `tarix.tgz`
  (one raw-deflate record per file), indexed by `tarixIndex.db`

## Project layout

```
src/main.rs      MCP server, tool definitions, HTML -> markdown
src/docsets.rs   docset discovery, index search, content lookup
src/tarix.rs     reader for the tarix archive format
tests/           integration tests: real MCP client driving the binary
```

The integration tests spawn the compiled binary through `rmcp`'s own client
over stdio and run a full session (handshake, tool listing, tool calls)
against the docsets on your machine. Without any docset installed they skip
gracefully.

## Status

v0.1.0 — end-to-end tested against the Rust docset (72k entries, tarix-packed),
on both transports (stdio and HTTP incl. bearer auth).

Known limitations:

* `#`-fragments in paths (Dash's internal anchor scheme) are stripped;
  `get_doc` returns the whole page
* docset versions are not reported — Zeal keeps them in its own database,
  not in the docset's `Info.plist`
