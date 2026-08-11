# Claude Code instructions

Use the repository-wide `AGENTS.md` contract. When a task spans unfamiliar files, use the local `kururu25 search` CLI first and pass only the focused JSON results into the working context when that is sufficient.

The same command contract is shared with Codex and Gemini; do not introduce a Claude-only search format.
If MCP is available, use the shared `kururu25-mcp` server and its `search_code` / `find_symbol` / `get_context` tools instead of inventing a Claude-specific adapter.
