use tantivy::schema::{
    FAST, Field, IndexRecordOption, STORED, STRING, Schema, TextFieldIndexing, TextOptions,
};

pub const CODE_TOKENIZER: &str = "code_ws";

#[derive(Debug, Clone, Copy)]
pub struct CodeSearchFields {
    pub chunk_id: Field,
    pub file_key: Field,
    pub repo_id: Field,
    pub path_raw: Field,
    pub path_text: Field,
    pub language: Field,
    pub symbol_raw: Field,
    pub symbol_text: Field,
    pub symbol_path_text: Field,
    pub symbol_kind: Field,
    pub chunk_kind: Field,
    pub parent_symbol: Field,
    pub identifiers: Field,
    pub comments: Field,
    pub imports: Field,
    pub code: Field,
    pub content_hash: Field,
    pub start_line: Field,
    pub end_line: Field,
    pub estimated_tokens: Field,
    pub fragment_index: Field,
    pub chunk_json: Field,
}

impl CodeSearchFields {
    pub fn from_schema(schema: &Schema) -> tantivy::Result<Self> {
        Ok(Self {
            chunk_id: schema.get_field("chunk_id")?,
            file_key: schema.get_field("file_key")?,
            repo_id: schema.get_field("repo_id")?,
            path_raw: schema.get_field("path_raw")?,
            path_text: schema.get_field("path_text")?,
            language: schema.get_field("language")?,
            symbol_raw: schema.get_field("symbol_raw")?,
            symbol_text: schema.get_field("symbol_text")?,
            symbol_path_text: schema.get_field("symbol_path_text")?,
            symbol_kind: schema.get_field("symbol_kind")?,
            chunk_kind: schema.get_field("chunk_kind")?,
            parent_symbol: schema.get_field("parent_symbol")?,
            identifiers: schema.get_field("identifiers")?,
            comments: schema.get_field("comments")?,
            imports: schema.get_field("imports")?,
            code: schema.get_field("code")?,
            content_hash: schema.get_field("content_hash")?,
            start_line: schema.get_field("start_line")?,
            end_line: schema.get_field("end_line")?,
            estimated_tokens: schema.get_field("estimated_tokens")?,
            fragment_index: schema.get_field("fragment_index")?,
            chunk_json: schema.get_field("chunk_json")?,
        })
    }
}

fn bm25_text() -> TextOptions {
    TextOptions::default().set_indexing_options(
        TextFieldIndexing::default()
            .set_tokenizer(CODE_TOKENIZER)
            .set_index_option(IndexRecordOption::WithFreqs),
    )
}

pub fn build_schema() -> (Schema, CodeSearchFields) {
    let mut builder = Schema::builder();

    let chunk_id = builder.add_text_field("chunk_id", STRING | STORED);
    let file_key = builder.add_text_field("file_key", STRING);
    let repo_id = builder.add_text_field("repo_id", STRING | STORED);
    let path_raw = builder.add_text_field("path_raw", STRING | STORED);
    let path_text = builder.add_text_field("path_text", bm25_text());
    let language = builder.add_text_field("language", STRING | STORED);
    let symbol_raw = builder.add_text_field("symbol_raw", STRING | STORED);
    let symbol_text = builder.add_text_field("symbol_text", bm25_text());
    let symbol_path_text = builder.add_text_field("symbol_path_text", bm25_text());
    let symbol_kind = builder.add_text_field("symbol_kind", STRING | STORED);
    let chunk_kind = builder.add_text_field("chunk_kind", STRING | STORED);
    let parent_symbol = builder.add_text_field("parent_symbol", STRING | STORED);
    let identifiers = builder.add_text_field("identifiers", bm25_text());
    let comments = builder.add_text_field("comments", bm25_text());
    let imports = builder.add_text_field("imports", bm25_text());
    let code = builder.add_text_field("code", bm25_text());
    let content_hash = builder.add_text_field("content_hash", STRING | STORED);
    let start_line = builder.add_u64_field("start_line", FAST | STORED);
    let end_line = builder.add_u64_field("end_line", FAST | STORED);
    let estimated_tokens = builder.add_u64_field("estimated_tokens", FAST | STORED);
    let fragment_index = builder.add_u64_field("fragment_index", FAST | STORED);
    let chunk_json = builder.add_text_field("chunk_json", STORED);

    let fields = CodeSearchFields {
        chunk_id,
        file_key,
        repo_id,
        path_raw,
        path_text,
        language,
        symbol_raw,
        symbol_text,
        symbol_path_text,
        symbol_kind,
        chunk_kind,
        parent_symbol,
        identifiers,
        comments,
        imports,
        code,
        content_hash,
        start_line,
        end_line,
        estimated_tokens,
        fragment_index,
        chunk_json,
    };

    (builder.build(), fields)
}
