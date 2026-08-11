use std::collections::HashSet;

use codesearch_core::{
    ChunkKind, CodeChunk, Language, RepoId, SourceRange, SymbolKind, content_hash,
    search_terms, stable_chunk_id,
};
use thiserror::Error;
use tree_sitter::{Node, Parser};

use crate::ChunkerConfig;

#[derive(Debug, Error)]
pub enum ChunkError {
    #[error("unsupported language: {0:?}")]
    UnsupportedLanguage(Language),

    #[error("failed to configure tree-sitter parser: {0}")]
    ParserLanguage(String),

    #[error("tree-sitter returned no syntax tree")]
    ParseFailed,

    #[error("invalid chunker configuration: target_max_lines must be > overlap_lines")]
    InvalidConfig,
}

pub trait LanguageChunker: Send + Sync {
    fn chunk(
        &self,
        repo_id: &RepoId,
        path: &str,
        language: Language,
        source: &str,
    ) -> Result<Vec<CodeChunk>, ChunkError>;
}

#[derive(Debug, Clone)]
pub struct TreeSitterChunker {
    config: ChunkerConfig,
}

#[derive(Debug, Clone)]
struct Container {
    name: String,
    kind: SymbolKind,
}

#[derive(Debug, Clone)]
struct SymbolDescriptor {
    name: String,
    kind: SymbolKind,
    is_container: bool,
    header_only: bool,
}

#[derive(Debug, Clone)]
struct ChunkMetadata {
    symbol: Option<String>,
    symbol_path: Option<String>,
    parent_symbol_path: Option<String>,
    symbol_kind: SymbolKind,
    chunk_kind: ChunkKind,
}

impl TreeSitterChunker {
    pub fn new(config: ChunkerConfig) -> Result<Self, ChunkError> {
        if config.target_max_lines == 0 || config.target_max_lines <= config.overlap_lines {
            return Err(ChunkError::InvalidConfig);
        }
        Ok(Self { config })
    }

    pub fn with_defaults() -> Self {
        Self {
            config: ChunkerConfig::default(),
        }
    }

    fn parser_for(language: Language) -> Result<Parser, ChunkError> {
        let ts_language: tree_sitter::Language = match language {
            Language::Rust => tree_sitter_rust::LANGUAGE.into(),
            Language::Python => tree_sitter_python::LANGUAGE.into(),
            Language::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
            Language::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Language::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
            Language::Unknown => return Err(ChunkError::UnsupportedLanguage(language)),
        };

        let mut parser = Parser::new();
        parser
            .set_language(&ts_language)
            .map_err(|error| ChunkError::ParserLanguage(error.to_string()))?;
        Ok(parser)
    }

    #[allow(clippy::too_many_arguments)]
    fn walk(
        &self,
        repo_id: &RepoId,
        path: &str,
        language: Language,
        source: &str,
        node: Node<'_>,
        containers: &mut Vec<Container>,
        chunks: &mut Vec<CodeChunk>,
    ) {
        let descriptor = self.describe_node(language, source, node, containers);
        let mut pushed_container = false;

        if let Some(descriptor) = descriptor {
            let parent_symbol_path = container_path(language, containers);
            let symbol_path = make_symbol_path(
                language,
                parent_symbol_path.as_deref(),
                &descriptor.name,
            );

            let (mut start_byte, mut end_byte) = self.node_span(language, source, node);
            if let Some(body) = node.child_by_field_name("body").filter(|_| descriptor.header_only) {
                end_byte = body.start_byte().max(start_byte);
            }

            if start_byte < end_byte {
                start_byte = self.leading_comment_start(source, node, start_byte);
                let metadata = ChunkMetadata {
                    symbol: Some(descriptor.name.clone()),
                    symbol_path: Some(symbol_path.clone()),
                    parent_symbol_path,
                    symbol_kind: descriptor.kind,
                    chunk_kind: if descriptor.is_container {
                        ChunkKind::ContainerHeader
                    } else {
                        ChunkKind::Symbol
                    },
                };

                self.emit_span(
                    repo_id,
                    path,
                    language,
                    source,
                    start_byte,
                    end_byte,
                    metadata,
                    chunks,
                );
            }

            if descriptor.is_container {
                containers.push(Container {
                    name: descriptor.name,
                    kind: descriptor.kind,
                });
                pushed_container = true;
            }
        }

        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            self.walk(
                repo_id,
                path,
                language,
                source,
                child,
                containers,
                chunks,
            );
        }

        if pushed_container {
            containers.pop();
        }
    }

    fn describe_node(
        &self,
        language: Language,
        source: &str,
        node: Node<'_>,
        containers: &[Container],
    ) -> Option<SymbolDescriptor> {
        let kind = node.kind();

        match language {
            Language::Rust => match kind {
                "function_item" => {
                    let method = containers.iter().rev().any(|container| {
                        matches!(container.kind, SymbolKind::Impl | SymbolKind::Trait)
                    });
                    named_descriptor(
                        source,
                        node,
                        if method {
                            SymbolKind::Method
                        } else {
                            SymbolKind::Function
                        },
                        false,
                        false,
                    )
                }
                "struct_item" => {
                    named_descriptor(source, node, SymbolKind::Struct, true, true)
                }
                "enum_item" => named_descriptor(source, node, SymbolKind::Enum, true, true),
                "trait_item" => {
                    named_descriptor(source, node, SymbolKind::Trait, true, true)
                }
                "type_item" => {
                    named_descriptor(source, node, SymbolKind::TypeAlias, false, false)
                }
                "macro_definition" => {
                    named_descriptor(source, node, SymbolKind::Macro, false, false)
                }
                "const_item" | "static_item" => {
                    named_descriptor(source, node, SymbolKind::Constant, false, false)
                }
                "impl_item" => {
                    let type_node = node.child_by_field_name("type")?;
                    let name = node_text(source, type_node)?.trim().to_string();
                    (!name.is_empty()).then_some(SymbolDescriptor {
                        name,
                        kind: SymbolKind::Impl,
                        is_container: true,
                        header_only: true,
                    })
                }
                _ => None,
            },
            Language::Python => match kind {
                "function_definition" => {
                    let method = containers
                        .iter()
                        .rev()
                        .any(|container| container.kind == SymbolKind::Class);
                    named_descriptor(
                        source,
                        node,
                        if method {
                            SymbolKind::Method
                        } else {
                            SymbolKind::Function
                        },
                        false,
                        false,
                    )
                }
                "class_definition" => {
                    named_descriptor(source, node, SymbolKind::Class, true, true)
                }
                _ => None,
            },
            Language::JavaScript => self.describe_ecmascript(source, node, false),
            Language::TypeScript | Language::Tsx => {
                self.describe_ecmascript(source, node, true)
            }
            Language::Unknown => None,
        }
    }

    fn describe_ecmascript(
        &self,
        source: &str,
        node: Node<'_>,
        typescript: bool,
    ) -> Option<SymbolDescriptor> {
        match node.kind() {
            "function_declaration" | "generator_function_declaration" => {
                named_descriptor(source, node, SymbolKind::Function, false, false)
            }
            "class_declaration" => {
                named_descriptor(source, node, SymbolKind::Class, true, true)
            }
            "method_definition" => {
                named_descriptor(source, node, SymbolKind::Method, false, false)
            }
            "variable_declarator" => {
                let value = node.child_by_field_name("value")?;
                if matches!(value.kind(), "arrow_function" | "function_expression") {
                    named_descriptor(source, node, SymbolKind::Function, false, false)
                } else {
                    None
                }
            }
            "interface_declaration" if typescript => {
                named_descriptor(source, node, SymbolKind::Interface, true, true)
            }
            "type_alias_declaration" if typescript => {
                named_descriptor(source, node, SymbolKind::TypeAlias, false, false)
            }
            "enum_declaration" if typescript => {
                named_descriptor(source, node, SymbolKind::Enum, true, true)
            }
            "abstract_class_declaration" if typescript => {
                named_descriptor(source, node, SymbolKind::Class, true, true)
            }
            _ => None,
        }
    }

    fn node_span(&self, language: Language, source: &str, node: Node<'_>) -> (usize, usize) {
        if language == Language::Python
            && let Some(parent) = node.parent().filter(|p| p.kind() == "decorated_definition")
        {
            return (parent.start_byte(), parent.end_byte());
        }
        (node.start_byte(), node.end_byte().min(source.len()))
    }

    fn leading_comment_start(&self, source: &str, node: Node<'_>, default: usize) -> usize {
        let Some(mut previous) = node.prev_named_sibling() else {
            return default;
        };

        let mut start = default;
        loop {
            if !is_comment_kind(previous.kind()) {
                break;
            }

            let gap = &source[previous.end_byte().min(source.len())..start.min(source.len())];
            if gap.chars().any(|ch| !ch.is_whitespace()) || gap.matches('\n').count() > 2 {
                break;
            }

            start = previous.start_byte();
            let Some(next_previous) = previous.prev_named_sibling() else {
                break;
            };
            previous = next_previous;
        }
        start
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_span(
        &self,
        repo_id: &RepoId,
        path: &str,
        language: Language,
        source: &str,
        start_byte: usize,
        end_byte: usize,
        metadata: ChunkMetadata,
        chunks: &mut Vec<CodeChunk>,
    ) {
        if start_byte >= end_byte || end_byte > source.len() {
            return;
        }

        let spans = split_span_by_lines(
            source,
            start_byte,
            end_byte,
            self.config.target_max_lines,
            self.config.overlap_lines,
        );
        let fragmented = spans.len() > 1;

        for (fragment_index, (fragment_start, fragment_end)) in spans.into_iter().enumerate() {
            let code = source[fragment_start..fragment_end].to_string();
            if code.trim().is_empty() {
                continue;
            }

            let range = SourceRange {
                start_byte: fragment_start as u64,
                end_byte: fragment_end as u64,
                start_line: line_of_byte(source, fragment_start),
                end_line: line_of_byte(source, fragment_end.saturating_sub(1)),
            };

            let fragment_index = u16::try_from(fragment_index).unwrap_or(u16::MAX);
            let chunk_kind = if fragmented {
                ChunkKind::OversizeFragment
            } else {
                metadata.chunk_kind
            };

            let comments = extract_leading_comments(&code);
            let identifiers = extract_identifiers(&code, self.config.max_identifiers);
            let imports = extract_imports(&code, self.config.max_imports);
            let estimated_tokens = estimate_tokens(&code);
            let chunk_id = stable_chunk_id(
                repo_id,
                path,
                metadata.symbol_path.as_deref(),
                metadata.symbol_kind,
                range,
                fragment_index,
            );

            chunks.push(CodeChunk {
                repo_id: repo_id.clone(),
                chunk_id,
                path: path.to_string(),
                language,
                symbol: metadata.symbol.clone(),
                symbol_path: metadata.symbol_path.clone(),
                parent_symbol_path: metadata.parent_symbol_path.clone(),
                symbol_kind: metadata.symbol_kind,
                chunk_kind,
                range,
                fragment_index,
                content_hash: content_hash(&code),
                code,
                comments,
                identifiers,
                imports,
                estimated_tokens,
            });
        }
    }
}

impl Default for TreeSitterChunker {
    fn default() -> Self {
        Self::with_defaults()
    }
}

impl LanguageChunker for TreeSitterChunker {
    fn chunk(
        &self,
        repo_id: &RepoId,
        path: &str,
        language: Language,
        source: &str,
    ) -> Result<Vec<CodeChunk>, ChunkError> {
        let mut parser = Self::parser_for(language)?;
        let tree = parser.parse(source, None).ok_or(ChunkError::ParseFailed)?;

        let mut chunks = Vec::new();
        let mut containers = Vec::new();
        self.walk(
            repo_id,
            path,
            language,
            source,
            tree.root_node(),
            &mut containers,
            &mut chunks,
        );

        chunks.sort_by_key(|chunk| (chunk.range.start_byte, chunk.range.end_byte));
        chunks.dedup_by(|left, right| {
            left.range == right.range
                && left.symbol_path == right.symbol_path
                && left.symbol_kind == right.symbol_kind
        });

        let first_start = chunks
            .iter()
            .map(|chunk| chunk.range.start_byte as usize)
            .min()
            .unwrap_or(source.len());

        if first_start > 0 && !source[..first_start].trim().is_empty() {
            let metadata = ChunkMetadata {
                symbol: None,
                symbol_path: None,
                parent_symbol_path: None,
                symbol_kind: SymbolKind::File,
                chunk_kind: ChunkKind::FilePreamble,
            };
            self.emit_span(
                repo_id,
                path,
                language,
                source,
                0,
                first_start,
                metadata,
                &mut chunks,
            );
        }

        if chunks.is_empty() && !source.trim().is_empty() {
            let metadata = ChunkMetadata {
                symbol: None,
                symbol_path: None,
                parent_symbol_path: None,
                symbol_kind: SymbolKind::File,
                chunk_kind: ChunkKind::FileFragment,
            };
            self.emit_span(
                repo_id,
                path,
                language,
                source,
                0,
                source.len(),
                metadata,
                &mut chunks,
            );
        }

        chunks.sort_by_key(|chunk| (chunk.range.start_byte, chunk.range.end_byte));
        Ok(chunks)
    }
}

fn named_descriptor(
    source: &str,
    node: Node<'_>,
    kind: SymbolKind,
    is_container: bool,
    header_only: bool,
) -> Option<SymbolDescriptor> {
    let name_node = node.child_by_field_name("name")?;
    let name = node_text(source, name_node)?.trim().to_string();
    (!name.is_empty()).then_some(SymbolDescriptor {
        name,
        kind,
        is_container,
        header_only,
    })
}

fn node_text<'a>(source: &'a str, node: Node<'_>) -> Option<&'a str> {
    source.get(node.start_byte()..node.end_byte())
}

fn container_path(language: Language, containers: &[Container]) -> Option<String> {
    if containers.is_empty() {
        return None;
    }
    Some(
        containers
            .iter()
            .map(|container| container.name.as_str())
            .collect::<Vec<_>>()
            .join(language.symbol_separator()),
    )
}

fn make_symbol_path(language: Language, parent: Option<&str>, symbol: &str) -> String {
    match parent {
        Some(parent) if !parent.is_empty() => {
            format!("{parent}{}{symbol}", language.symbol_separator())
        }
        _ => symbol.to_string(),
    }
}

fn is_comment_kind(kind: &str) -> bool {
    kind == "comment" || kind.ends_with("_comment")
}

fn line_of_byte(source: &str, byte: usize) -> u32 {
    let byte = byte.min(source.len());
    source.as_bytes()[..byte]
        .iter()
        .filter(|&&value| value == b'\n')
        .count()
        .saturating_add(1)
        .try_into()
        .unwrap_or(u32::MAX)
}

fn split_span_by_lines(
    source: &str,
    start_byte: usize,
    end_byte: usize,
    target_max_lines: usize,
    overlap_lines: usize,
) -> Vec<(usize, usize)> {
    let mut line_starts = vec![start_byte];
    for (offset, byte) in source.as_bytes()[start_byte..end_byte].iter().enumerate() {
        if *byte == b'\n' {
            let next = start_byte + offset + 1;
            if next < end_byte {
                line_starts.push(next);
            }
        }
    }
    line_starts.push(end_byte);

    let line_count = line_starts.len().saturating_sub(1);
    if line_count <= target_max_lines {
        return vec![(start_byte, end_byte)];
    }

    let mut spans = Vec::new();
    let mut first_line = 0usize;
    while first_line < line_count {
        let end_line = (first_line + target_max_lines).min(line_count);
        spans.push((line_starts[first_line], line_starts[end_line]));
        if end_line == line_count {
            break;
        }
        let next = end_line.saturating_sub(overlap_lines);
        first_line = next.max(first_line + 1);
    }
    spans
}

fn extract_leading_comments(code: &str) -> String {
    let mut comments = Vec::new();
    let mut in_block_comment = false;

    for line in code.lines() {
        let trimmed = line.trim_start();
        if in_block_comment {
            comments.push(line);
            if trimmed.contains("*/") {
                in_block_comment = false;
            }
            continue;
        }

        if trimmed.starts_with("//") || trimmed.starts_with('#') {
            comments.push(line);
            continue;
        }

        if trimmed.starts_with("/*") {
            comments.push(line);
            in_block_comment = !trimmed.contains("*/");
            continue;
        }

        if trimmed.is_empty() && comments.is_empty() {
            continue;
        }
        break;
    }

    comments.join("\n")
}

fn extract_identifiers(code: &str, limit: usize) -> Vec<String> {
    let mut seen = HashSet::new();
    search_terms(code)
        .into_iter()
        .filter(|term| seen.insert(term.clone()))
        .take(limit)
        .collect()
}

fn extract_imports(code: &str, limit: usize) -> Vec<String> {
    code.lines()
        .map(str::trim)
        .filter(|line| {
            line.starts_with("use ")
                || line.starts_with("pub use ")
                || line.starts_with("import ")
                || line.starts_with("from ")
                || line.starts_with("require(")
                || line.contains("require(")
        })
        .take(limit)
        .map(str::to_string)
        .collect()
}

fn estimate_tokens(code: &str) -> u32 {
    let chars = code.chars().count();
    chars
        .div_ceil(4)
        .max(1)
        .try_into()
        .unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo() -> RepoId {
        RepoId::new("test")
    }

    #[test]
    fn rust_impl_method_gets_parent_symbol() {
        let source = r#"
use std::time::Duration;

impl EmailService {
    pub fn verify_email(&self) -> bool {
        true
    }
}
"#;
        let chunks = TreeSitterChunker::default()
            .chunk(&repo(), "src/email.rs", Language::Rust, source)
            .expect("chunk rust");

        assert!(chunks.iter().any(|chunk| {
            chunk.symbol.as_deref() == Some("verify_email")
                && chunk.symbol_path.as_deref() == Some("EmailService::verify_email")
                && chunk.symbol_kind == SymbolKind::Method
        }));
        assert!(chunks.iter().any(|chunk| chunk.chunk_kind == ChunkKind::FilePreamble));
    }

    #[test]
    fn python_class_method_gets_parent_symbol() {
        let source = r#"
class EmailService:
    def verify_email(self):
        return True
"#;
        let chunks = TreeSitterChunker::default()
            .chunk(&repo(), "app/email.py", Language::Python, source)
            .expect("chunk python");

        assert!(chunks.iter().any(|chunk| {
            chunk.symbol_path.as_deref() == Some("EmailService.verify_email")
                && chunk.symbol_kind == SymbolKind::Method
        }));
    }

    #[test]
    fn javascript_arrow_function_is_indexed() {
        let source = "const verifyEmail = async () => true;";
        let chunks = TreeSitterChunker::default()
            .chunk(&repo(), "web/email.js", Language::JavaScript, source)
            .expect("chunk javascript");

        assert!(chunks.iter().any(|chunk| {
            chunk.symbol.as_deref() == Some("verifyEmail")
                && chunk.symbol_kind == SymbolKind::Function
        }));
    }

    #[test]
    fn typescript_interface_is_indexed() {
        let source = "interface Session { token: string }";
        let chunks = TreeSitterChunker::default()
            .chunk(&repo(), "web/session.ts", Language::TypeScript, source)
            .expect("chunk typescript");

        assert!(chunks.iter().any(|chunk| {
            chunk.symbol.as_deref() == Some("Session")
                && chunk.symbol_kind == SymbolKind::Interface
        }));
    }
}
