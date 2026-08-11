# Shared AI-agent integration

`kururu25` is designed as a vendor-neutral local retrieval layer. Codex, Claude Code, and Gemini should use the same command and JSON shape so that a repository can be moved between agents without changing the search workflow.

## Recommended workflow

```text
agent receives repository-level task
        |
        v
kururu25 search --root <repo> --query "<focused terms>" --limit 3 --format json
        |
        v
read result metadata and selected code chunks
        |
        +--> widen to limit 5 or 10 only when needed
        |
        +--> inspect exact source/tests before making a change
```

The default JSON response contains:

- `results[].path`, `symbol`, and line range for navigation;
- `results[].code` for focused context;
- `estimated_tokens` for rough context sizing;
- `scan` counters for reproducible diagnostics.

The CLI currently rebuilds an in-memory index for each search. Persistent indexes, `.gitignore`-aware crawling, and watch mode remain follow-up work. Clients without MCP support can continue to use the shared CLI through normal local command execution.

## MCP transport

The repository now also provides a vendor-neutral stdio adapter. Configure the same command in any MCP-capable Codex, Claude Code, or Gemini client configuration; only the client-specific configuration file location differs.

```json
{
  "mcpServers": {
    "kururu25": {
      "command": "target/debug/kururu25-mcp",
      "args": ["--root", "/path/to/repository"]
    }
  }
}
```

On Windows, use `target\\debug\\kururu25-mcp.exe` and an absolute repository path. The server owns one fixed canonical root for its process and exposes four deterministic tools: `search_code`, `find_symbol`, `get_context`, and `explain_search`. `search_code` and `find_symbol` return short snippets; `get_context` is the explicit expansion step keyed by stable `chunk_id`; `explain_search` uses the same in-memory BM25 scores as the CLI.

All successful structured tool results include both MCP `structuredContent` and a JSON `TextContent` compatibility representation. The server writes no normal logs to stdout, so the stdio stream remains valid JSON-RPC. Invalid arguments are returned as tool errors rather than terminating the server.

The adapter is intentionally stateless with respect to MCP connection history: a `chunk_id` is self-contained, and a new process rebuilds its index from the configured root. Persistent indexes, `.gitignore`-aware crawling, watch mode, and HTTP transport remain follow-up work. HTTP, when added, must bind only to loopback by default.

## Context reduction policy

The agent should prefer the smallest result limit that answers the question. Benchmarking the current implementation against four real Rust files produced roughly 95–98% code-context reduction at BM25 top-3, but this is not a guarantee of answer quality or billable-token savings. The agent must still verify the selected result against the actual source and tests.
