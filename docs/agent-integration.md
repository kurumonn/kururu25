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

The CLI currently rebuilds an in-memory index for each search. Persistent indexes, `.gitignore`-aware crawling, watch mode, and an MCP adapter remain follow-up work. Until the MCP adapter exists, all three agents can use the shared CLI through their normal local command execution.

## Context reduction policy

The agent should prefer the smallest result limit that answers the question. Benchmarking the current implementation against four real Rust files produced roughly 95–98% code-context reduction at BM25 top-3, but this is not a guarantee of answer quality or billable-token savings. The agent must still verify the selected result against the actual source and tests.
