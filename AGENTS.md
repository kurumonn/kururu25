# kururu25 agent usage

This repository provides `kururu25`, a local BM25 code-retrieval CLI intended to be shared by Codex, Claude Code, and Gemini. It is an optional context-reduction tool, not a replacement for tests or source review.

## When to use it

Use the local search before opening broad source context when a task involves any of the following:

- locating an unfamiliar symbol, behavior, or error across multiple files;
- debugging a cross-module flow;
- answering a repository-level question where the relevant files are not already known.

Skip it for a small one-file edit when the target is already known. Do not claim that it was used unless the command actually ran and produced output.

## Common command

The stable machine-readable contract is:

```text
kururu25 search --root <repository-root> --query "<focused query>" --limit 3 --format json
```

Use `results[].code` as the initial context and widen `--limit` only when the result is insufficient. Prefer focused queries containing the symbol, behavior, or error rather than a generic repository description.

If the binary is not on `PATH`, build it from this repository and invoke the resulting binary, or use:

```text
cargo run -q --manifest-path <kururu25>/Cargo.toml -p kururu25 -- search --root <repository-root> --query "<focused query>" --limit 3 --format json
```

When the client supports MCP and `kururu25-mcp` is configured, prefer its `search_code` or `find_symbol` tool, then use `get_context` with the returned `chunk_id`. The MCP server command is `kururu25-mcp --root <repository-root>`; the CLI remains the fallback for clients without MCP support.

## Safety and truthfulness

- Keep `--root` at the intended repository root; the CLI returns source code from that root.
- The MVP skips VCS/build/dependency directories, symlinks, binary files, and source files over 1 MiB, but it does not yet read `.gitignore`.
- Do not pass secrets or unrelated personal directories as the root.
- `estimated_tokens` is a character-based approximation. Treat it as a context-sizing hint, not an API billing measurement.
- If `kururu25` is unavailable, use normal repository tools and record that the fallback was used.
