use std::env;
use std::path::PathBuf;

use codesearch_core::RepoId;
use codesearch_index::SearchHit;
use kururu25::{RepositoryError, RepositoryIndex, ScanStats};
use thiserror::Error;

const DEFAULT_LIMIT: usize = 3;
const MAX_LIMIT: usize = 100;

#[derive(Debug, Error)]
enum CliError {
    #[error("{0}")]
    Usage(String),

    #[error(transparent)]
    Repository(#[from] RepositoryError),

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
    let repository = RepositoryIndex::build(&command.root)?;
    let hits = repository.search(&command.query, command.limit)?;
    match command.format {
        OutputFormat::Json => print_json(
            &command,
            repository.root(),
            repository.repo_id(),
            repository.stats(),
            &hits,
        )?,
        OutputFormat::Text => print_text(&command, repository.root(), repository.stats(), &hits),
    }
    Ok(())
}

fn print_json(
    command: &SearchCommand,
    root: &std::path::Path,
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

fn print_text(
    command: &SearchCommand,
    root: &std::path::Path,
    stats: &ScanStats,
    hits: &[SearchHit],
) {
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
  kururu25-mcp --root PATH
  kururu25 --version

The default output is JSON and contains only the selected code chunks.
The scanner supports Rust, Python, JavaScript, TypeScript, and TSX.
It skips VCS/build/dependency directories, symlinks, secret/database files,
binary files, and files over 1 MiB.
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
}
