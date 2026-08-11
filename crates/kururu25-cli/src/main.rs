use std::env;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use codesearch_chunker::{LanguageChunker, TreeSitterChunker};
use codesearch_core::{CodeChunk, Language, RepoId};
use codesearch_index::{CodeIndex, IndexError, SearchHit};
use thiserror::Error;

const DEFAULT_LIMIT: usize = 3;
const MAX_LIMIT: usize = 100;
const MAX_SOURCE_BYTES: u64 = 1024 * 1024;
const SKIP_DIRS: [&str; 8] = [
    ".codesearch",
    ".git",
    ".venv",
    "__pycache__",
    "node_modules",
    "target",
    "vendor",
    "venv",
];

#[derive(Debug, Error)]
enum CliError {
    #[error("{0}")]
    Usage(String),

    #[error("root is not a directory: {0}")]
    InvalidRoot(PathBuf),

    #[error(transparent)]
    Io(#[from] std::io::Error),

    #[error("invalid repository-relative path: {0}")]
    InvalidRelativePath(PathBuf),

    #[error(transparent)]
    Chunker(#[from] codesearch_chunker::ChunkError),

    #[error(transparent)]
    Index(#[from] IndexError),

    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutputFormat {
    Json,
    Text,
}

#[derive(Debug)]
struct SearchCommand {
    root: PathBuf,
    query: String,
    limit: usize,
    format: OutputFormat,
}

#[derive(Debug, Default)]
struct ScanStats {
    scanned_files: usize,
    indexed_files: usize,
    skipped_files: usize,
    chunks: usize,
}

#[derive(Debug)]
struct SourceFile {
    path: String,
    language: Language,
    source: String,
}

fn main() {
    if let Err(error) = run() {
        eprintln!("kururu25: {error}");
        std::process::exit(2);
    }
}

fn run() -> Result<(), CliError> {
    let args = env::args().skip(1).collect::<Vec<_>>();
    match parse_command(&args)? {
        Command::Help => {
            print_help();
            Ok(())
        }
        Command::Version => {
            println!("kururu25 {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Command::Search(command) => run_search(command),
    }
}

enum Command {
    Help,
    Version,
    Search(SearchCommand),
}

fn parse_command(args: &[String]) -> Result<Command, CliError> {
    let Some(command) = args.first().map(String::as_str) else {
        return Ok(Command::Help);
    };

    match command {
        "help" | "--help" | "-h" => Ok(Command::Help),
        "--version" | "-V" => Ok(Command::Version),
        "search" => parse_search_command(&args[1..]),
        other => Err(CliError::Usage(format!(
            "unknown command `{other}`; use `kururu25 help`"
        ))),
    }
}

fn parse_search_command(args: &[String]) -> Result<Command, CliError> {
    let mut root = None;
    let mut query = None;
    let mut limit = DEFAULT_LIMIT;
    let mut format = OutputFormat::Json;
    let mut index = 0;

    while index < args.len() {
        let flag = args[index].as_str();
        match flag {
            "--root" => {
                root = Some(next_value(args, &mut index, flag)?.into());
            }
            "--query" => {
                query = Some(next_value(args, &mut index, flag)?);
            }
            "--limit" => {
                let value = next_value(args, &mut index, flag)?;
                limit = value.parse().map_err(|_| {
                    CliError::Usage(format!("--limit must be a positive integer, got `{value}`"))
                })?;
                if limit == 0 {
                    return Err(CliError::Usage(
                        "--limit must be greater than zero".to_owned(),
                    ));
                }
                if limit > MAX_LIMIT {
                    return Err(CliError::Usage(format!(
                        "--limit must not exceed {MAX_LIMIT}"
                    )));
                }
            }
            "--format" => {
                let value = next_value(args, &mut index, flag)?;
                format = match value.as_str() {
                    "json" => OutputFormat::Json,
                    "text" => OutputFormat::Text,
                    _ => {
                        return Err(CliError::Usage(
                            "--format must be `json` or `text`".to_owned(),
                        ));
                    }
                };
            }
            "--help" | "-h" => return Ok(Command::Help),
            other => {
                return Err(CliError::Usage(format!(
                    "unknown search option `{other}`; use `kururu25 help`"
                )));
            }
        }
        index += 1;
    }

    let root = root.ok_or_else(|| CliError::Usage("search requires --root PATH".to_owned()))?;
    let query = query.ok_or_else(|| CliError::Usage("search requires --query TEXT".to_owned()))?;
    if query.trim().is_empty() {
        return Err(CliError::Usage(
            "--query must contain at least one non-whitespace character".to_owned(),
        ));
    }

    Ok(Command::Search(SearchCommand {
        root,
        query,
        limit,
        format,
    }))
}

fn next_value(args: &[String], index: &mut usize, flag: &str) -> Result<String, CliError> {
    *index += 1;
    args.get(*index)
        .cloned()
        .ok_or_else(|| CliError::Usage(format!("{flag} requires a value")))
}

fn run_search(command: SearchCommand) -> Result<(), CliError> {
    let root = fs::canonicalize(&command.root)?;
    if !root.is_dir() {
        return Err(CliError::InvalidRoot(root));
    }

    let repo_name = root
        .file_name()
        .and_then(OsStr::to_str)
        .filter(|name| !name.is_empty())
        .unwrap_or("repository");
    let repo_id = RepoId::new(repo_name.to_owned());
    let mut stats = ScanStats::default();
    let mut source_files = Vec::new();
    visit_directory(&root, &root, &mut source_files, &mut stats)?;

    let chunker = TreeSitterChunker::default();
    let mut chunks = Vec::<CodeChunk>::new();
    for source_file in source_files {
        let file_chunks = chunker.chunk(
            &repo_id,
            &source_file.path,
            source_file.language,
            &source_file.source,
        )?;
        if !file_chunks.is_empty() {
            stats.indexed_files += 1;
            stats.chunks += file_chunks.len();
            chunks.extend(file_chunks);
        }
    }

    let index = CodeIndex::in_memory()?;
    let mut writer = index.writer()?;
    writer.add_chunks(chunks.iter())?;
    writer.commit()?;
    drop(writer);
    index.reload()?;

    let hits = index.search(&command.query, command.limit)?;
    match command.format {
        OutputFormat::Json => print_json(&command, &root, &repo_id, &stats, &hits)?,
        OutputFormat::Text => print_text(&command, &root, &stats, &hits),
    }
    Ok(())
}

fn visit_directory(
    root: &Path,
    current: &Path,
    files: &mut Vec<SourceFile>,
    stats: &mut ScanStats,
) -> Result<(), CliError> {
    let mut entries = fs::read_dir(current)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|entry| entry.path());

    for entry in entries {
        let path = entry.path();
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            stats.skipped_files += 1;
            continue;
        }

        if file_type.is_dir() {
            if should_skip_dir(entry.file_name().as_os_str()) {
                continue;
            }
            visit_directory(root, &path, files, stats)?;
            continue;
        }

        if !file_type.is_file() || Language::from_path(&path) == Language::Unknown {
            continue;
        }
        stats.scanned_files += 1;

        if entry.metadata()?.len() > MAX_SOURCE_BYTES {
            stats.skipped_files += 1;
            continue;
        }

        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(_) => {
                stats.skipped_files += 1;
                continue;
            }
        };
        let source = match String::from_utf8(bytes) {
            Ok(source) => source,
            Err(_) => {
                stats.skipped_files += 1;
                continue;
            }
        };
        let relative = path
            .strip_prefix(root)
            .map_err(|_| CliError::InvalidRelativePath(path.clone()))?;
        let relative = normalize_relative_path(relative)?;
        files.push(SourceFile {
            path: relative,
            language: Language::from_path(&path),
            source,
        });
    }
    Ok(())
}

fn normalize_relative_path(path: &Path) -> Result<String, CliError> {
    let normalized = path.to_string_lossy().replace('\\', "/");
    if normalized.is_empty()
        || normalized.starts_with('/')
        || normalized.split('/').any(|component| component == "..")
    {
        return Err(CliError::InvalidRelativePath(path.to_path_buf()));
    }
    Ok(normalized)
}

fn should_skip_dir(name: &OsStr) -> bool {
    SKIP_DIRS
        .iter()
        .any(|candidate| name == OsStr::new(candidate))
}

fn print_json(
    command: &SearchCommand,
    root: &Path,
    repo_id: &RepoId,
    stats: &ScanStats,
    hits: &[SearchHit],
) -> Result<(), CliError> {
    let results = hits
        .iter()
        .map(|hit| {
            serde_json::json!({
                "score": hit.score,
                "path": hit.chunk.path,
                "language": hit.chunk.language.as_str(),
                "symbol": hit.chunk.symbol,
                "symbol_path": hit.chunk.symbol_path,
                "symbol_kind": hit.chunk.symbol_kind.as_str(),
                "chunk_kind": hit.chunk.chunk_kind.as_str(),
                "start_line": hit.chunk.range.start_line,
                "end_line": hit.chunk.range.end_line,
                "estimated_tokens": hit.chunk.estimated_tokens,
                "code": hit.chunk.code,
            })
        })
        .collect::<Vec<_>>();
    let estimated_tokens = hits
        .iter()
        .map(|hit| u64::from(hit.chunk.estimated_tokens))
        .sum::<u64>();
    let output = serde_json::json!({
        "tool": "kururu25",
        "version": env!("CARGO_PKG_VERSION"),
        "query": command.query,
        "root": root,
        "repo_id": repo_id,
        "limit": command.limit,
        "scan": {
            "scanned_files": stats.scanned_files,
            "indexed_files": stats.indexed_files,
            "skipped_files": stats.skipped_files,
            "chunks": stats.chunks,
        },
        "result_count": results.len(),
        "estimated_tokens": estimated_tokens,
        "results": results,
    });
    println!("{}", serde_json::to_string_pretty(&output)?);
    Ok(())
}

fn print_text(command: &SearchCommand, root: &Path, stats: &ScanStats, hits: &[SearchHit]) {
    println!(
        "query={:?} root={} indexed_files={} chunks={} results={}",
        command.query,
        root.display(),
        stats.indexed_files,
        stats.chunks,
        hits.len()
    );
    for (index, hit) in hits.iter().enumerate() {
        println!(
            "\n[{}] score={:.3} {}:{}-{} symbol={:?} estimated_tokens={}",
            index + 1,
            hit.score,
            hit.chunk.path,
            hit.chunk.range.start_line,
            hit.chunk.range.end_line,
            hit.chunk.symbol,
            hit.chunk.estimated_tokens,
        );
        println!("{}", hit.chunk.code);
    }
}

fn print_help() {
    println!(
        r#"kururu25 - local BM25 code retrieval for AI agents

USAGE:
  kururu25 search --root PATH --query TEXT [--limit N] [--format json|text]
  kururu25 --version

The default output is JSON and contains only the selected code chunks.
The scanner supports Rust, Python, JavaScript, TypeScript, and TSX.
It skips VCS/build/dependency directories, symlinks, binary files, and files over 1 MiB.
"#
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn parses_machine_readable_search_defaults() {
        let command = parse_command(&args(&[
            "search",
            "--root",
            ".",
            "--query",
            "stable chunk id",
        ]))
        .expect("parse");
        let Command::Search(command) = command else {
            panic!("expected search command");
        };
        assert_eq!(command.root, PathBuf::from("."));
        assert_eq!(command.query, "stable chunk id");
        assert_eq!(command.limit, DEFAULT_LIMIT);
        assert_eq!(command.format, OutputFormat::Json);
    }

    #[test]
    fn rejects_empty_query_and_zero_limit() {
        assert!(parse_command(&args(&["search", "--root", ".", "--query", " ",])).is_err());
        assert!(
            parse_command(&args(&[
                "search", "--root", ".", "--query", "code", "--limit", "0",
            ]))
            .is_err()
        );
        assert!(
            parse_command(&args(&[
                "search", "--root", ".", "--query", "code", "--limit", "101",
            ]))
            .is_err()
        );
    }

    #[test]
    fn skips_dependency_and_build_directories() {
        assert!(should_skip_dir(OsStr::new(".git")));
        assert!(should_skip_dir(OsStr::new("node_modules")));
        assert!(!should_skip_dir(OsStr::new("src")));
    }

    #[test]
    fn normalizes_only_repository_relative_paths() {
        assert_eq!(
            normalize_relative_path(Path::new("src\\lib.rs")).unwrap(),
            "src/lib.rs"
        );
        assert!(normalize_relative_path(Path::new("../outside.rs")).is_err());
        assert!(normalize_relative_path(Path::new("/absolute.rs")).is_err());
    }
}
