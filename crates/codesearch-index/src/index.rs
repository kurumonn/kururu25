use std::path::Path;

use codesearch_core::{CodeChunk, RepoId, file_key, search_terms};
use tantivy::collector::TopDocs;
use tantivy::query::{BooleanQuery, BoostQuery, Occur, Query, TermQuery};
use tantivy::schema::{IndexRecordOption, TantivyDocument, Value};
use tantivy::tokenizer::{LowerCaser, RemoveLongFilter, TextAnalyzer, WhitespaceTokenizer};
use tantivy::{Index, IndexReader, IndexWriter, ReloadPolicy, Term};
use thiserror::Error;

use crate::document::chunk_to_document;
use crate::schema::{CODE_TOKENIZER, CodeSearchFields, build_schema};

const DEFAULT_WRITER_HEAP_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum IndexError {
    #[error(transparent)]
    Tantivy(#[from] tantivy::TantivyError),

    #[error(transparent)]
    SerdeJson(#[from] serde_json::Error),

    #[error(transparent)]
    Io(#[from] std::io::Error),

    #[error("stored chunk document is missing chunk_json")]
    MissingChunkJson,
}

#[derive(Debug, Clone)]
pub struct SearchHit {
    pub score: f32,
    pub chunk: CodeChunk,
}

pub struct CodeIndex {
    index: Index,
    reader: IndexReader,
    fields: CodeSearchFields,
}

pub struct CodeIndexWriter {
    writer: IndexWriter<TantivyDocument>,
    fields: CodeSearchFields,
}

impl CodeIndex {
    pub fn in_memory() -> Result<Self, IndexError> {
        let (schema, fields) = build_schema();
        let index = Index::create_in_ram(schema);
        register_tokenizers(&index);
        let reader = manual_reader(&index)?;
        Ok(Self {
            index,
            reader,
            fields,
        })
    }

    pub fn create_in_dir(path: impl AsRef<Path>) -> Result<Self, IndexError> {
        std::fs::create_dir_all(path.as_ref())?;
        let (schema, fields) = build_schema();
        let index = Index::create_in_dir(path, schema)?;
        register_tokenizers(&index);
        let reader = manual_reader(&index)?;
        Ok(Self {
            index,
            reader,
            fields,
        })
    }

    pub fn open_in_dir(path: impl AsRef<Path>) -> Result<Self, IndexError> {
        let index = Index::open_in_dir(path)?;
        register_tokenizers(&index);
        let fields = CodeSearchFields::from_schema(&index.schema())?;
        let reader = manual_reader(&index)?;
        Ok(Self {
            index,
            reader,
            fields,
        })
    }

    pub fn writer(&self) -> Result<CodeIndexWriter, IndexError> {
        self.writer_with_heap(DEFAULT_WRITER_HEAP_BYTES)
    }

    pub fn writer_with_heap(&self, heap_bytes: usize) -> Result<CodeIndexWriter, IndexError> {
        let writer = self.index.writer::<TantivyDocument>(heap_bytes)?;
        Ok(CodeIndexWriter {
            writer,
            fields: self.fields,
        })
    }

    pub fn reload(&self) -> Result<(), IndexError> {
        self.reader.reload()?;
        Ok(())
    }

    pub fn search(&self, query_text: &str, limit: usize) -> Result<Vec<SearchHit>, IndexError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let Some(query) = self.build_query(query_text) else {
            return Ok(Vec::new());
        };

        let searcher = self.reader.searcher();
        let top_docs = searcher.search(
            query.as_ref(),
            &TopDocs::with_limit(limit).order_by_score(),
        )?;

        top_docs
            .into_iter()
            .map(|(score, address)| {
                let document: TantivyDocument = searcher.doc(address)?;
                let chunk = decode_chunk(&document, self.fields)?;
                Ok(SearchHit { score, chunk })
            })
            .collect()
    }

    pub fn get_chunk(&self, chunk_id: &str) -> Result<Option<CodeChunk>, IndexError> {
        let searcher = self.reader.searcher();
        let query = TermQuery::new(
            Term::from_field_text(self.fields.chunk_id, chunk_id),
            IndexRecordOption::Basic,
        );
        let mut results = searcher.search(&query, &TopDocs::with_limit(1).order_by_score())?;
        let Some((_score, address)) = results.pop() else {
            return Ok(None);
        };
        let document: TantivyDocument = searcher.doc(address)?;
        Ok(Some(decode_chunk(&document, self.fields)?))
    }

    fn build_query(&self, query_text: &str) -> Option<Box<dyn Query>> {
        let terms = search_terms(query_text);
        if terms.is_empty() {
            return None;
        }

        let weighted_fields = [
            (self.fields.symbol_text, 6.0f32),
            (self.fields.symbol_path_text, 5.0f32),
            (self.fields.identifiers, 3.5f32),
            (self.fields.path_text, 3.0f32),
            (self.fields.imports, 2.0f32),
            (self.fields.comments, 1.7f32),
            (self.fields.code, 1.0f32),
        ];

        let mut clauses: Vec<(Occur, Box<dyn Query>)> = Vec::new();
        for term_text in terms.iter().take(24) {
            for (field, boost) in weighted_fields {
                let term = Term::from_field_text(field, term_text);
                let term_query = TermQuery::new(term, IndexRecordOption::WithFreqs);
                clauses.push((
                    Occur::Should,
                    Box::new(BoostQuery::new(Box::new(term_query), boost)),
                ));
            }
        }

        let exact_symbol = query_text.trim().to_lowercase();
        if !exact_symbol.is_empty() && !exact_symbol.chars().any(char::is_whitespace) {
            let exact_query = TermQuery::new(
                Term::from_field_text(self.fields.symbol_raw, &exact_symbol),
                IndexRecordOption::Basic,
            );
            clauses.push((
                Occur::Should,
                Box::new(BoostQuery::new(Box::new(exact_query), 10.0)),
            ));
        }

        Some(Box::new(BooleanQuery::new(clauses)))
    }
}

impl CodeIndexWriter {
    pub fn add_chunks<'a>(
        &mut self,
        chunks: impl IntoIterator<Item = &'a CodeChunk>,
    ) -> Result<(), IndexError> {
        for chunk in chunks {
            self.writer.add_document(chunk_to_document(self.fields, chunk)?)?;
        }
        Ok(())
    }

    pub fn replace_file<'a>(
        &mut self,
        repo_id: &RepoId,
        path: &str,
        chunks: impl IntoIterator<Item = &'a CodeChunk>,
    ) -> Result<(), IndexError> {
        self.writer.delete_term(Term::from_field_text(
            self.fields.file_key,
            &file_key(repo_id, path),
        ));
        self.add_chunks(chunks)
    }

    pub fn delete_file(&mut self, repo_id: &RepoId, path: &str) {
        self.writer.delete_term(Term::from_field_text(
            self.fields.file_key,
            &file_key(repo_id, path),
        ));
    }

    pub fn commit(&mut self) -> Result<u64, IndexError> {
        Ok(self.writer.commit()?)
    }
}

fn register_tokenizers(index: &Index) {
    let analyzer = TextAnalyzer::builder(WhitespaceTokenizer::default())
        .filter(RemoveLongFilter::limit(100))
        .filter(LowerCaser)
        .build();
    index.tokenizers().register(CODE_TOKENIZER, analyzer);
}

fn manual_reader(index: &Index) -> Result<IndexReader, IndexError> {
    Ok(index
        .reader_builder()
        .reload_policy(ReloadPolicy::Manual)
        .try_into()?)
}

fn decode_chunk(
    document: &TantivyDocument,
    fields: CodeSearchFields,
) -> Result<CodeChunk, IndexError> {
    let json = document
        .get_first(fields.chunk_json)
        .and_then(|value| value.as_str())
        .ok_or(IndexError::MissingChunkJson)?;
    Ok(serde_json::from_str(json)?)
}

#[cfg(test)]
mod tests {
    use codesearch_chunker::{LanguageChunker, TreeSitterChunker};
    use codesearch_core::{Language, RepoId};

    use super::*;

    #[test]
    fn indexes_and_searches_chunked_code() {
        let repo_id = RepoId::new("demo");
        let source = r#"
class EmailVerificationService:
    def verify_email_token(self, token):
        # OTP expiration validation
        return token is not None
"#;

        let chunks = TreeSitterChunker::default()
            .chunk(
                &repo_id,
                "accounts/email_verification.py",
                Language::Python,
                source,
            )
            .expect("chunk source");

        let index = CodeIndex::in_memory().expect("create index");
        let mut writer = index.writer().expect("create writer");
        writer.add_chunks(&chunks).expect("add chunks");
        writer.commit().expect("commit");
        drop(writer);
        index.reload().expect("reload");

        let hits = index.search("email OTP expiration", 10).expect("search");
        assert!(!hits.is_empty());
        assert!(hits.iter().any(|hit| {
            hit.chunk.symbol.as_deref() == Some("verify_email_token")
        }));
    }

    #[test]
    fn replace_file_removes_old_chunks() {
        let repo_id = RepoId::new("demo");
        let index = CodeIndex::in_memory().expect("create index");
        let chunker = TreeSitterChunker::default();

        let old_chunks = chunker
            .chunk(
                &repo_id,
                "src/auth.rs",
                Language::Rust,
                "pub fn old_authentication_handler() {}",
            )
            .expect("old chunks");

        let new_chunks = chunker
            .chunk(
                &repo_id,
                "src/auth.rs",
                Language::Rust,
                "pub fn new_authentication_handler() {}",
            )
            .expect("new chunks");

        let mut writer = index.writer().expect("writer");
        writer
            .replace_file(&repo_id, "src/auth.rs", &old_chunks)
            .expect("insert old");
        writer.commit().expect("commit old");
        index.reload().expect("reload old");
        assert!(!index.search("old_authentication_handler", 5).unwrap().is_empty());

        writer
            .replace_file(&repo_id, "src/auth.rs", &new_chunks)
            .expect("replace new");
        writer.commit().expect("commit new");
        index.reload().expect("reload new");

        assert!(
            index
                .get_chunk(old_chunks[0].chunk_id.as_str())
                .expect("get_chunk")
                .is_none()
        );
        let found = index.search("old_authentication_handler", 5).unwrap();
        assert!(!found
            .iter()
            .any(|hit| hit.chunk.symbol.as_deref() == Some("old_authentication_handler")));
        assert!(!index.search("new_authentication_handler", 5).unwrap().is_empty());
    }
}
