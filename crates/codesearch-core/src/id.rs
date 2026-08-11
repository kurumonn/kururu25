use blake3::Hasher;

use crate::{ChunkId, RepoId, SourceRange, SymbolKind};

pub fn content_hash(content: &str) -> String {
    blake3::hash(content.as_bytes()).to_hex().to_string()
}

pub fn file_key(repo_id: &RepoId, path: &str) -> String {
    let mut hasher = Hasher::new();
    hasher.update(repo_id.as_str().as_bytes());
    hasher.update(&[0]);
    hasher.update(path.as_bytes());
    hasher.finalize().to_hex().to_string()
}

pub fn stable_chunk_id(
    repo_id: &RepoId,
    path: &str,
    symbol_path: Option<&str>,
    symbol_kind: SymbolKind,
    range: SourceRange,
    fragment_index: u16,
) -> ChunkId {
    let mut hasher = Hasher::new();
    hasher.update(repo_id.as_str().as_bytes());
    hasher.update(&[0]);
    hasher.update(path.as_bytes());
    hasher.update(&[0]);
    hasher.update(symbol_path.unwrap_or("<file>").as_bytes());
    hasher.update(&[0]);
    hasher.update(symbol_kind.as_str().as_bytes());
    hasher.update(&[0]);
    hasher.update(&range.start_line.to_le_bytes());
    hasher.update(&fragment_index.to_le_bytes());
    ChunkId(hasher.finalize().to_hex().to_string())
}
