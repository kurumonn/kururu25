# codesearch-rs MVP

Rust + Tree-sitter + Tantivy で構成した BM25 ベースのコード検索MVPです。

このスナップショットに含めている範囲は次の3層です。

1. `codesearch-core` — ドメインモデル、ID/hash、コード検索用token展開
2. `codesearch-chunker` — Tree-sitterによる Rust/Python/JavaScript/TypeScript/TSX のAST chunk化
3. `codesearch-index` — Tantivy schema、BM25 field boost、file単位replace、検索

## Toolchain

- Rust 1.97.1
- Edition 2024
- Tantivy 0.26.1
- tree-sitter 0.26.12
- tree-sitter-rust 0.24.2
- tree-sitter-python 0.25.0
- tree-sitter-javascript 0.25.0
- tree-sitter-typescript 0.23.2

主要な検索・構文解析依存は `Cargo.toml` で exact pin しています。

## Build

```bash
cargo build --workspace --all-targets
```

## Test

```bash
cargo test --workspace
```

## Docker verification

```bash
docker build -t codesearch-rs-check .
```

`Dockerfile` は Rust 1.97.1 で `cargo build --workspace --all-targets` と `cargo test --workspace` を実行します。

## Clippy

```bash
cargo clippy --workspace --all-targets --all-features -- -D warnings
```

## Demo

```bash
cargo run -p codesearch-index --example demo
```

デモはPythonコードをTree-sitterでchunk化し、in-memory Tantivy indexへ投入して、`email OTP expiration` を検索します。

## Agent CLI

Claude Code、Codex、Geminiなど複数のAIエージェントから同じローカル検索を使えるよう、`kururu25` CLIを提供します。

```bash
cargo run -p kururu25 -- search \
  --root /path/to/repository \
  --query "authentication token expiration" \
  --limit 3 \
  --format json
```

出力は検索上位chunkのコード、symbol、行範囲、`estimated_tokens`を含むJSONです。詳細な利用契約は[`AGENTS.md`](AGENTS.md)と[`docs/agent-integration.md`](docs/agent-integration.md)を参照してください。

## MCP adapter

MCP対応クライアントでは、同じ検索エンジンをstdioで公開できます。クライアントごとに検索形式を変えず、次の1コマンドをMCP server commandとして登録してください。

```bash
cargo run -p kururu25 --bin kururu25-mcp -- --root /path/to/repository
```

ビルド済みバイナリを使う場合は `target/debug/kururu25-mcp --root /path/to/repository`（Windowsは`target\\debug\\kururu25-mcp.exe`）です。stdoutはMCP JSON-RPC専用、診断ログはstderrです。

公開するtoolは次の4つです。

- `search_code` — BM25上位結果のmetadataと短いsnippet
- `find_symbol` — exact symbol / symbol pathの検索
- `get_context` — `chunk_id`とneighbor depth・token budgetによる局所context
- `explain_search` — CLIと同じscoreとfield matchの説明

server起動時に指定したrootだけをcanonicalizeして読み込みます。VCS/build/dependency、symlink、secret/database拡張子、1 MiB超のsourceは除外し、検索結果で全ファイルを返さず、必要な詳細を`get_context`へ分離します。

## Architecture

```text
source code
    |
    v
codesearch-core
  model / id / search_terms
    |
    v
codesearch-chunker
  Tree-sitter AST walker
  function / method / class / impl / interface ...
    |
    v
CodeChunk[]
    |
    v
codesearch-index
  normalized search text
  Tantivy BM25
  symbol/path/identifier field boost
    |
    v
SearchHit[]
    |
    +--> kururu25 CLI JSON
    |
    +--> kururu25-mcp (stdio / tools/list / tools/call)
```

## Chunking behavior

### Rust

- `function_item`
- `struct_item`
- `enum_item`
- `trait_item`
- `type_item`
- `macro_definition`
- `const_item`
- `static_item`
- `impl_item`
- `impl`配下の`function_item`は`Method`

### Python

- `function_definition`
- `class_definition`
- class配下のfunctionは`Method`
- decorated functionはdecoratorを含むrangeへ拡張

### JavaScript

- function declaration
- class declaration
- method definition
- variable declarator + arrow/function expression

### TypeScript / TSX

JavaScriptに加えて次を扱います。

- interface declaration
- type alias declaration
- enum declaration
- abstract class declaration

`.ts` と `.tsx` は別grammarを使用します。

## Search fields and initial boosts

| Field | Initial boost |
|---|---:|
| symbol | 6.0 |
| symbol path | 5.0 |
| identifiers | 3.5 |
| path | 3.0 |
| imports | 2.0 |
| comments | 1.7 |
| code | 1.0 |
| exact symbol | 10.0 |

boost値はMVP初期値です。quality datasetで調整してください。

## File replacement

増分更新ではchunk単位patchではなくfile単位のdelete-and-reinsertを前提にしています。

```text
file changed
    |
    v
delete_term(file_key)
    |
    v
add new chunks
    |
    v
commit
    |
    v
reader.reload()
```

`file_key`は`repo_id + path`からBLAKE3で作成します。

## Token normalization

`codesearch-core::search_terms` は最低限、次を展開します。

```text
verify_email
=> verify_email, verify, email

OAuth2CallbackHandler
=> oauth2callbackhandler, oauth, 2, callback, handler, ...

有効期限
=> 有効期限, 有効, 効期, 期限
```

Tantivy側では展開済みtokenを空白区切りにし、`WhitespaceTokenizer + LowerCaser`でindexします。

## Current limitations

このMVPには、意図的に次をまだ含めていません。

- persistent index / crawler / `.gitignore` walker
- notifyによるwatch mode
- symbol/call/import graph
- semantic/vector retrieval
- query synonym dictionary
- reranker / query coverage score
- file全域のgap fragment抽出（現状は先頭preambleとsymbolを主対象）
- Java/Ruby/Go/C/C++/C#等のgrammar

また、巨大な**単一行**のsymbolはline-based fragmenterでは細分化されません。hard byte limitは次段で追加してください。

## CI

`.github/workflows/ci.yml` は以下を実行します。

- `cargo build --workspace --all-targets`
- `cargo test --workspace`
- `cargo clippy --workspace --all-targets --all-features`
