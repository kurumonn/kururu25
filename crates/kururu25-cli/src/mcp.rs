use std::sync::Arc;

use codesearch_core::CodeChunk;
use codesearch_index::SearchHit;
use rmcp::{
    Json, ServerHandler,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{Implementation, ServerCapabilities, ServerInfo},
    schemars, tool, tool_handler, tool_router,
};
use serde::{Deserialize, Serialize};

use crate::RepositoryIndex;

const DEFAULT_LIMIT: usize = 8;
const MAX_LIMIT: usize = 20;
const MAX_CANDIDATE_LIMIT: usize = 100;
const DEFAULT_NEIGHBOR_DEPTH: usize = 1;
const MAX_NEIGHBOR_DEPTH: usize = 5;
const DEFAULT_TOKEN_BUDGET: u32 = 1_200;
const MAX_TOKEN_BUDGET: u32 = 12_000;
const MAX_SNIPPET_LINES: usize = 20;
const MAX_SNIPPET_CHARS: usize = 4_000;

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SearchCodeArgs {
    #[schemars(description = "Focused natural-language or symbol query")]
    pub query: String,
    #[serde(default)]
    pub repo_id: Option<String>,
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub candidate_limit: Option<u32>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub path_prefix: Option<String>,
}

#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct SearchCodeOutput {
    pub query: String,
    pub hits: Vec<SearchCodeHit>,
}

#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct SearchCodeHit {
    pub chunk_id: String,
    pub path: String,
    pub symbol_path: Option<String>,
    pub start_line: u32,
    pub end_line: u32,
    pub score: f32,
    pub snippet: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct FindSymbolArgs {
    #[schemars(description = "Symbol name or symbol path to locate")]
    pub symbol: String,
    #[serde(default = "default_true")]
    pub exact: bool,
    #[serde(default)]
    pub repo_id: Option<String>,
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub path_prefix: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct GetContextArgs {
    #[schemars(description = "Stable chunk_id returned by another tool")]
    pub chunk_id: String,
    #[serde(default)]
    pub neighbor_depth: Option<u32>,
    #[serde(default)]
    pub token_budget: Option<u32>,
}

#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct GetContextOutput {
    pub chunk_id: String,
    pub path: String,
    pub chunks: Vec<ContextChunk>,
    pub estimated_tokens: u32,
    pub token_budget: u32,
}

#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct ContextChunk {
    pub chunk_id: String,
    pub path: String,
    pub symbol_path: Option<String>,
    pub start_line: u32,
    pub end_line: u32,
    pub estimated_tokens: u32,
    pub is_target: bool,
    pub code: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ExplainSearchArgs {
    pub query: String,
    #[serde(default)]
    pub repo_id: Option<String>,
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub candidate_limit: Option<u32>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub path_prefix: Option<String>,
}

#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct ExplainSearchOutput {
    pub query: String,
    pub scoring: String,
    pub hits: Vec<ExplainSearchHit>,
}

#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct ExplainSearchHit {
    pub chunk_id: String,
    pub path: String,
    pub symbol_path: Option<String>,
    pub start_line: u32,
    pub end_line: u32,
    pub score: f32,
    pub matched_fields: Vec<String>,
}

#[derive(Clone)]
pub struct CodeSearchMcp {
    #[allow(dead_code)]
    tool_router: ToolRouter<Self>,
    repository: Arc<RepositoryIndex>,
}

impl CodeSearchMcp {
    pub fn new(repository: RepositoryIndex) -> Self {
        Self {
            tool_router: Self::tool_router(),
            repository: Arc::new(repository),
        }
    }
}

#[tool_router]
impl CodeSearchMcp {
    #[tool(
        name = "search_code",
        description = "Search the configured repository with the same BM25 index as the kururu25 CLI. Returns metadata and short snippets only."
    )]
    pub fn search_code(
        &self,
        Parameters(args): Parameters<SearchCodeArgs>,
    ) -> Result<Json<SearchCodeOutput>, String> {
        let limit = checked_limit(args.limit, DEFAULT_LIMIT, "limit")?;
        let candidate_limit = checked_candidate_limit(args.candidate_limit, limit)?;
        let hits = self.search_filtered(
            &args.query,
            limit,
            candidate_limit,
            args.repo_id.as_deref(),
            args.language.as_deref(),
            args.path_prefix.as_deref(),
        )?;
        Ok(Json(SearchCodeOutput {
            query: args.query,
            hits: hits.iter().map(SearchCodeHit::from_hit).collect(),
        }))
    }

    #[tool(
        name = "find_symbol",
        description = "Locate an exact symbol or symbol path in the configured repository and return short snippets."
    )]
    pub fn find_symbol(
        &self,
        Parameters(args): Parameters<FindSymbolArgs>,
    ) -> Result<Json<SearchCodeOutput>, String> {
        let symbol = args.symbol.trim();
        if symbol.is_empty() {
            return Err("symbol must contain at least one non-whitespace character".to_owned());
        }
        let limit = checked_limit(args.limit, DEFAULT_LIMIT, "limit")?;
        let candidate_limit = if args.exact {
            MAX_CANDIDATE_LIMIT
        } else {
            checked_candidate_limit(None, limit)?
        };
        let result_limit = if args.exact {
            MAX_CANDIDATE_LIMIT
        } else {
            limit
        };
        let candidates = self.search_filtered(
            symbol,
            result_limit,
            candidate_limit,
            args.repo_id.as_deref(),
            args.language.as_deref(),
            args.path_prefix.as_deref(),
        )?;
        let hits = if args.exact {
            let symbol_lower = symbol.to_ascii_lowercase();
            candidates
                .into_iter()
                .filter(|hit| symbol_matches(&hit.chunk, &symbol_lower))
                .take(limit)
                .collect::<Vec<_>>()
        } else {
            candidates
        };
        Ok(Json(SearchCodeOutput {
            query: symbol.to_owned(),
            hits: hits.iter().map(SearchCodeHit::from_hit).collect(),
        }))
    }

    #[tool(
        name = "get_context",
        description = "Return a stable chunk and nearby chunks from the same file within an explicit token budget."
    )]
    pub fn get_context(
        &self,
        Parameters(args): Parameters<GetContextArgs>,
    ) -> Result<Json<GetContextOutput>, String> {
        let depth = checked_bounded_u32(
            args.neighbor_depth,
            DEFAULT_NEIGHBOR_DEPTH as u32,
            MAX_NEIGHBOR_DEPTH as u32,
            "neighbor_depth",
        )? as usize;
        let token_budget = checked_bounded_u32(
            args.token_budget,
            DEFAULT_TOKEN_BUDGET,
            MAX_TOKEN_BUDGET,
            "token_budget",
        )?;
        if token_budget == 0 {
            return Err("token_budget must be greater than zero".to_owned());
        }
        let target_index = self
            .repository
            .chunks()
            .iter()
            .position(|chunk| chunk.chunk_id.as_str() == args.chunk_id)
            .ok_or_else(|| format!("chunk_id not found: {}", args.chunk_id))?;
        let target = &self.repository.chunks()[target_index];
        let mut same_file = self
            .repository
            .chunks()
            .iter()
            .enumerate()
            .filter(|(_, chunk)| chunk.repo_id == target.repo_id && chunk.path == target.path)
            .collect::<Vec<_>>();
        same_file
            .sort_by_key(|(index, chunk)| (chunk.range.start_line, chunk.range.end_line, *index));
        let target_position = same_file
            .iter()
            .position(|(index, _)| *index == target_index)
            .ok_or_else(|| "target chunk is not present in its source file".to_owned())?;

        let mut candidate_positions = vec![target_position];
        for distance in 1..=depth {
            if let Some(previous) = target_position.checked_sub(distance) {
                candidate_positions.push(previous);
            }
            let next = target_position + distance;
            if next < same_file.len() {
                candidate_positions.push(next);
            }
        }

        let mut remaining = token_budget;
        let mut contexts = Vec::new();
        for (position, candidate_position) in candidate_positions.into_iter().enumerate() {
            let (_, chunk) = same_file[candidate_position];
            let estimated_tokens = chunk.estimated_tokens;
            if estimated_tokens > remaining && !contexts.is_empty() {
                continue;
            }
            let (code, emitted_tokens) = if estimated_tokens > remaining {
                (
                    truncate_chars(&chunk.code, remaining as usize * 4),
                    remaining,
                )
            } else {
                (chunk.code.clone(), estimated_tokens)
            };
            contexts.push(ContextChunk {
                chunk_id: chunk.chunk_id.to_string(),
                path: chunk.path.clone(),
                symbol_path: chunk.symbol_path.clone(),
                start_line: chunk.range.start_line,
                end_line: chunk.range.end_line,
                estimated_tokens: emitted_tokens,
                is_target: position == 0,
                code,
            });
            remaining = remaining.saturating_sub(emitted_tokens);
            if remaining == 0 {
                break;
            }
        }

        let estimated_tokens = contexts
            .iter()
            .map(|context| context.estimated_tokens)
            .sum();
        Ok(Json(GetContextOutput {
            chunk_id: target.chunk_id.to_string(),
            path: target.path.clone(),
            chunks: contexts,
            estimated_tokens,
            token_budget,
        }))
    }

    #[tool(
        name = "explain_search",
        description = "Explain which indexed fields contributed to the same BM25 ranking used by search_code."
    )]
    pub fn explain_search(
        &self,
        Parameters(args): Parameters<ExplainSearchArgs>,
    ) -> Result<Json<ExplainSearchOutput>, String> {
        let limit = checked_limit(args.limit, DEFAULT_LIMIT, "limit")?;
        let candidate_limit = checked_candidate_limit(args.candidate_limit, limit)?;
        let hits = self.search_filtered(
            &args.query,
            limit,
            candidate_limit,
            args.repo_id.as_deref(),
            args.language.as_deref(),
            args.path_prefix.as_deref(),
        )?;
        Ok(Json(ExplainSearchOutput {
            query: args.query.clone(),
            scoring: "Tantivy BM25 from the shared index; field boosts are symbol 6.0, symbol_path 5.0, identifiers 3.5, path 3.0, imports 2.0, comments 1.7, code 1.0, plus an exact single-token symbol boost of 10.0.".to_owned(),
            hits: hits
                .iter()
                .map(|hit| ExplainSearchHit {
                    chunk_id: hit.chunk.chunk_id.to_string(),
                    path: hit.chunk.path.clone(),
                    symbol_path: hit.chunk.symbol_path.clone(),
                    start_line: hit.chunk.range.start_line,
                    end_line: hit.chunk.range.end_line,
                    score: hit.score,
                    matched_fields: matched_fields(&hit.chunk, &args.query),
                })
                .collect(),
        }))
    }
}

impl CodeSearchMcp {
    fn search_filtered(
        &self,
        query: &str,
        limit: usize,
        candidate_limit: usize,
        repo_id: Option<&str>,
        language: Option<&str>,
        path_prefix: Option<&str>,
    ) -> Result<Vec<SearchHit>, String> {
        if query.trim().is_empty() {
            return Err("query must contain at least one non-whitespace character".to_owned());
        }
        let normalized_language = validate_language(language)?;
        let normalized_prefix = normalize_path_prefix(path_prefix)?;
        let hits = self
            .repository
            .search(query, candidate_limit)
            .map_err(|error| format!("search failed: {error}"))?;
        Ok(hits
            .into_iter()
            .filter(|hit| {
                repo_id.is_none_or(|value| value == hit.chunk.repo_id.as_str())
                    && normalized_language
                        .as_deref()
                        .is_none_or(|value| value == hit.chunk.language.as_str())
                    && normalized_prefix.as_deref().is_none_or(|prefix| {
                        hit.chunk.path == prefix
                            || hit.chunk.path.starts_with(&format!("{prefix}/"))
                    })
            })
            .take(limit)
            .collect())
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for CodeSearchMcp {
    fn get_info(&self) -> ServerInfo {
        ServerInfo::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("kururu25", env!("CARGO_PKG_VERSION")))
            .with_instructions(
                "kururu25 MCP server: search a fixed repository root without exposing full files by default.",
            )
    }
}

impl SearchCodeHit {
    fn from_hit(hit: &SearchHit) -> Self {
        Self {
            chunk_id: hit.chunk.chunk_id.to_string(),
            path: hit.chunk.path.clone(),
            symbol_path: hit.chunk.symbol_path.clone(),
            start_line: hit.chunk.range.start_line,
            end_line: hit.chunk.range.end_line,
            score: hit.score,
            snippet: short_snippet(&hit.chunk.code),
        }
    }
}

fn default_true() -> bool {
    true
}

fn checked_limit(value: Option<u32>, default: usize, name: &str) -> Result<usize, String> {
    let value = value.unwrap_or(default as u32) as usize;
    if value == 0 || value > MAX_LIMIT {
        return Err(format!("{name} must be between 1 and {MAX_LIMIT}"));
    }
    Ok(value)
}

fn checked_candidate_limit(value: Option<u32>, limit: usize) -> Result<usize, String> {
    let default = limit.saturating_mul(4).max(limit);
    let value = value.unwrap_or(default as u32) as usize;
    if value == 0 || value > MAX_CANDIDATE_LIMIT {
        return Err(format!(
            "candidate_limit must be between 1 and {MAX_CANDIDATE_LIMIT}"
        ));
    }
    Ok(value)
}

fn checked_bounded_u32(
    value: Option<u32>,
    default: u32,
    max: u32,
    name: &str,
) -> Result<u32, String> {
    let value = value.unwrap_or(default);
    if value > max {
        return Err(format!("{name} must not exceed {max}"));
    }
    Ok(value)
}

fn validate_language(language: Option<&str>) -> Result<Option<String>, String> {
    let Some(language) = language else {
        return Ok(None);
    };
    let language = language.trim().to_ascii_lowercase();
    if matches!(
        language.as_str(),
        "rust" | "python" | "javascript" | "typescript" | "tsx"
    ) {
        Ok(Some(language))
    } else {
        Err(format!("unsupported language filter: {language}"))
    }
}

fn normalize_path_prefix(path_prefix: Option<&str>) -> Result<Option<String>, String> {
    let Some(path_prefix) = path_prefix else {
        return Ok(None);
    };
    let normalized = path_prefix.trim().replace('\\', "/");
    if normalized.is_empty() {
        return Ok(None);
    }
    if normalized.starts_with('/')
        || normalized.contains(':')
        || normalized.split('/').any(|component| component == "..")
    {
        return Err("path_prefix must be repository-relative".to_owned());
    }
    let normalized = normalized
        .trim_start_matches("./")
        .trim_end_matches('/')
        .to_owned();
    if normalized.is_empty() {
        Ok(None)
    } else {
        Ok(Some(normalized))
    }
}

fn symbol_matches(chunk: &CodeChunk, query: &str) -> bool {
    let query = query.to_ascii_lowercase();
    chunk
        .symbol
        .as_deref()
        .is_some_and(|symbol| symbol.to_ascii_lowercase() == query)
        || chunk.symbol_path.as_deref().is_some_and(|symbol_path| {
            let symbol_path = symbol_path.to_ascii_lowercase();
            symbol_path == query
                || symbol_path
                    .rsplit([':', '.'])
                    .next()
                    .is_some_and(|leaf| leaf == query)
        })
}

fn matched_fields(chunk: &CodeChunk, query: &str) -> Vec<String> {
    let terms = query
        .split_whitespace()
        .map(str::to_ascii_lowercase)
        .filter(|term| !term.is_empty())
        .collect::<Vec<_>>();
    let fields = [
        (
            "symbol",
            chunk.symbol.as_deref().unwrap_or_default().to_owned(),
        ),
        (
            "symbol_path",
            chunk.symbol_path.as_deref().unwrap_or_default().to_owned(),
        ),
        ("identifiers", chunk.identifiers.join(" ")),
        ("path", chunk.path.clone()),
        ("imports", chunk.imports.join(" ")),
        ("comments", chunk.comments.clone()),
        ("code", chunk.code.clone()),
    ];
    fields
        .into_iter()
        .filter(|(_, value)| {
            let value = value.to_ascii_lowercase();
            terms.iter().any(|term| value.contains(term))
        })
        .map(|(name, _)| name.to_owned())
        .collect()
}

fn short_snippet(code: &str) -> String {
    let lines = code.lines().take(MAX_SNIPPET_LINES).collect::<Vec<_>>();
    truncate_chars(&lines.join("\n"), MAX_SNIPPET_CHARS)
}

fn truncate_chars(value: &str, max_chars: usize) -> String {
    let mut output = value.chars().take(max_chars).collect::<String>();
    if value.chars().count() > max_chars {
        output.push_str("\n…");
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_parent_path_prefixes() {
        assert!(normalize_path_prefix(Some("../outside")).is_err());
        assert!(normalize_path_prefix(Some("src/lib")).is_ok());
    }

    #[test]
    fn snippets_are_line_and_character_bounded() {
        let source = (0..40)
            .map(|line| format!("{line}: {}", "x".repeat(300)))
            .collect::<Vec<_>>()
            .join("\n");
        let snippet = short_snippet(&source);
        assert!(snippet.lines().count() <= MAX_SNIPPET_LINES + 1);
        assert!(snippet.chars().count() <= MAX_SNIPPET_CHARS + 2);
    }
}
