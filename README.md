# zeal-docs-mcp

MCP server that gives AI assistants offline access to your [Zeal](https://zealdocs.org)
/ Dash docsets — no web lookup for API signatures needed.

Written in Rust against the official [`rmcp`](https://crates.io/crates/rmcp) SDK
(MCP spec 2026-07-28, backwards compatible). Single static binary, read-only access.

## Tools (3 — deliberately lean)

| Tool | Purpose |
|---|---|
| `list_docsets` | Inventory of installed docsets (slug, name, entry count, storage format) |
| `search_docs` | Name search in one docset: exact → prefix → substring ranking, returns `{name, type, path}` |
| `get_doc` | Fetch a document as clean markdown (scripts/styles stripped, truncatable via `max_chars`) |

Note: docsets are **name** indexes, not full-text. Use qualified identifiers
(`std::vec::Vec`, `QPushButton::click`), not prose keywords.

## Supported docset layouts

* Classic: `Contents/Resources/Documents/**.html`
* Newer Zeal downloads: `Contents/Resources/tarix.tgz` + `tarixIndex.db`
  (raw-deflate-per-record tarix containers, decoded per Zeal's own reader)

Docsets are discovered in `$ZEAL_DOCSETS_PATH` (if set), else Zeal's default
Linux location `~/.local/share/Zeal/Zeal/docsets` (note the capitalized
`Zeal/Zeal`, Qt layout), else the first CLI argument overrides both.

## Build & test

```sh
cargo build --release      # binary at target/release/zeal-docs-mcp
cargo test --release       # unit tests + real-protocol integration tests
```

The integration tests (`tests/integration.rs`) spawn the compiled binary via
`rmcp`'s client over stdio and run a full MCP session against the docsets
installed on the machine.

## Wire it into a client

OpenCode (`opencode.json`):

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

Claude Desktop / any stdio MCP client:

```json
{
  "mcpServers": {
    "zeal-docs": { "command": "/ABSOLUTE/PATH/TO/zeal-docs-mcp" }
  }
}
```

Optionally pass the docset directory as the first argument or set
`ZEAL_DOCSETS_PATH` in the server env.

## Status

v0.1.0 — working with the Rust docset (72k entries, tarix-packed) end to end.
Not yet handled: HTML `#` fragments pointing into Dash anchor scheme (stripped;
you get the whole page), docset version reporting (Zeal keeps versions in its
own DB, not in Info.plist).
