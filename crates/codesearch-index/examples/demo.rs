use codesearch_chunker::{LanguageChunker, TreeSitterChunker};
use codesearch_core::{Language, RepoId};
use codesearch_index::CodeIndex;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let repo_id = RepoId::new("demo");
    let source = r#"
class EmailVerificationService:
    def verify_email_token(self, token):
        # OTP expiration validation
        return token is not None
"#;

    let chunks = TreeSitterChunker::default().chunk(
        &repo_id,
        "accounts/email_verification.py",
        Language::Python,
        source,
    )?;

    let index = CodeIndex::in_memory()?;
    let mut writer = index.writer()?;
    writer.add_chunks(&chunks)?;
    writer.commit()?;
    drop(writer);
    index.reload()?;

    for hit in index.search("email OTP expiration", 5)? {
        println!(
            "{:.3} {}:{}-{} {}",
            hit.score,
            hit.chunk.path,
            hit.chunk.range.start_line,
            hit.chunk.range.end_line,
            hit.chunk.symbol_path.as_deref().unwrap_or("<file>"),
        );
    }

    Ok(())
}
