use codesearch_core::{CodeChunk, file_key, index_text};
use tantivy::TantivyDocument;

use crate::{CodeSearchFields, IndexError};

pub(crate) fn chunk_to_document(
    fields: CodeSearchFields,
    chunk: &CodeChunk,
) -> Result<TantivyDocument, IndexError> {
    let mut document = TantivyDocument::new();

    let chunk_file_key = file_key(&chunk.repo_id, &chunk.path);

    document.add_text(fields.chunk_id, chunk.chunk_id.as_str());
    document.add_text(fields.file_key, chunk_file_key);
    document.add_text(fields.repo_id, chunk.repo_id.as_str());
    document.add_text(fields.path_raw, &chunk.path);
    document.add_text(fields.path_text, index_text(&chunk.path));
    document.add_text(fields.language, chunk.language.as_str());

    if let Some(symbol) = chunk.symbol.as_deref() {
        document.add_text(fields.symbol_raw, symbol.to_lowercase());
        document.add_text(fields.symbol_text, index_text(symbol));
    }

    if let Some(symbol_path) = chunk.symbol_path.as_deref() {
        document.add_text(fields.symbol_path_text, index_text(symbol_path));
    }

    document.add_text(fields.symbol_kind, chunk.symbol_kind.as_str());
    document.add_text(fields.chunk_kind, chunk.chunk_kind.as_str());

    if let Some(parent) = chunk.parent_symbol_path.as_deref() {
        document.add_text(fields.parent_symbol, parent);
    }

    document.add_text(fields.identifiers, chunk.identifiers.join(" "));
    document.add_text(fields.comments, index_text(&chunk.comments));
    document.add_text(fields.imports, index_text(&chunk.imports.join(" ")));
    document.add_text(fields.code, index_text(&chunk.code));
    document.add_text(fields.content_hash, &chunk.content_hash);
    document.add_u64(fields.start_line, u64::from(chunk.range.start_line));
    document.add_u64(fields.end_line, u64::from(chunk.range.end_line));
    document.add_u64(fields.estimated_tokens, u64::from(chunk.estimated_tokens));
    document.add_u64(fields.fragment_index, u64::from(chunk.fragment_index));
    document.add_text(fields.chunk_json, serde_json::to_string(chunk)?);

    Ok(document)
}
