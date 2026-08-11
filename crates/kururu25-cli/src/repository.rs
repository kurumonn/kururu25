use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use codesearch_chunker::{LanguageChunker, TreeSitterChunker};
use codesearch_core::{CodeChunk, Language, RepoId};
use codesearch_index::{CodeIndex, IndexError, SearchHit};
use thiserror::Error;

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
pub enum RepositoryError {
    #[error("root is not a directory: {0}")]
    InvalidRoot(PathBuf),

    #[error("invalid repository-relative path: {0}")]
    InvalidRelativePath(PathBuf),

    #[error(transparent)]
    Io(#[from] std::io::Error),

    #[error(transparent)]
    Chunker(#[from] codesearch_chunker::ChunkError),

    #[error(transparent)]
    Index(#[from] IndexError),
}

#[derive(Debug, Clone, Default)]
pub struct ScanStats {
    pub scanned_files: usize,
    pub indexed_files: usize,
    pub skipped_files: usize,
    pub chunks: usize,
}

#[derive(Debug)]
struct SourceFile {
    path: String,
    language: Language,
    source: String,
}

pub struct RepositoryIndex {
    root: PathBuf,
    repo_id: RepoId,
    stats: ScanStats,
    chunks: Vec<CodeChunk>,
    index: CodeIndex,
}

impl RepositoryIndex {
    pub fn build(root: impl AsRef<Path>) -> Result<Self, RepositoryError> {
        let root = fs::canonicalize(root.as_ref())?;
        if !root.is_dir() {
            return Err(RepositoryError::InvalidRoot(root));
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
        let mut chunks = Vec::new();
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

        Ok(Self {
            root,
            repo_id,
            stats,
            chunks,
            index,
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn repo_id(&self) -> &RepoId {
        &self.repo_id
    }

    pub fn stats(&self) -> &ScanStats {
        &self.stats
    }

    pub fn chunks(&self) -> &[CodeChunk] {
        &self.chunks
    }

    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>, RepositoryError> {
        Ok(self.index.search(query, limit)?)
    }
}

fn visit_directory(
    root: &Path,
    current: &Path,
    files: &mut Vec<SourceFile>,
    stats: &mut ScanStats,
) -> Result<(), RepositoryError> {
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

        if !file_type.is_file()
            || Language::from_path(&path) == Language::Unknown
            || should_skip_file(&path)
        {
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
            .map_err(|_| RepositoryError::InvalidRelativePath(path.clone()))?;
        let relative = normalize_relative_path(relative)?;
        files.push(SourceFile {
            path: relative,
            language: Language::from_path(&path),
            source,
        });
    }
    Ok(())
}

fn normalize_relative_path(path: &Path) -> Result<String, RepositoryError> {
    let normalized = path.to_string_lossy().replace('\\', "/");
    if normalized.is_empty()
        || normalized.starts_with('/')
        || normalized.split('/').any(|component| component == "..")
    {
        return Err(RepositoryError::InvalidRelativePath(path.to_path_buf()));
    }
    Ok(normalized)
}

fn should_skip_dir(name: &OsStr) -> bool {
    SKIP_DIRS
        .iter()
        .any(|candidate| name == OsStr::new(candidate))
}

fn should_skip_file(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(OsStr::to_str)
        .unwrap_or_default()
        .to_ascii_lowercase();
    let extension = path
        .extension()
        .and_then(OsStr::to_str)
        .unwrap_or_default()
        .to_ascii_lowercase();

    name == ".env"
        || name.starts_with(".env.")
        || name == "id_rsa"
        || name.contains("credential")
        || name.contains("secret")
        || matches!(
            extension.as_str(),
            "db" | "dump" | "key" | "pem" | "sql" | "sqlite" | "sqlite3"
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_dependency_and_build_directories() {
        assert!(should_skip_dir(OsStr::new(".git")));
        assert!(should_skip_dir(OsStr::new("node_modules")));
        assert!(!should_skip_dir(OsStr::new("src")));
    }

    #[test]
    fn skips_secret_and_database_files() {
        assert!(should_skip_file(Path::new(".env")));
        assert!(should_skip_file(Path::new("config/server.pem")));
        assert!(should_skip_file(Path::new("backup.sqlite3")));
        assert!(!should_skip_file(Path::new("src/main.rs")));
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
