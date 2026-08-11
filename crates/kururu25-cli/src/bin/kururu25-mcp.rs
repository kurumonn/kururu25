use std::env;
use std::path::PathBuf;

use kururu25::{RepositoryIndex, mcp::CodeSearchMcp};
use rmcp::ServiceExt;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = parse_root(&env::args().skip(1).collect::<Vec<_>>())?;
    let repository = RepositoryIndex::build(root)?;
    let service = CodeSearchMcp::new(repository)
        .serve(rmcp::transport::stdio())
        .await?;
    service.waiting().await?;
    Ok(())
}

fn parse_root(args: &[String]) -> Result<PathBuf, std::io::Error> {
    let mut root = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--root" => {
                index += 1;
                root = Some(args.get(index).cloned().ok_or_else(|| {
                    std::io::Error::new(std::io::ErrorKind::InvalidInput, "--root requires PATH")
                })?);
            }
            "--help" | "-h" => {
                println!("kururu25-mcp --root PATH");
                std::process::exit(0);
            }
            other => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!("unknown option `{other}`; use --root PATH"),
                ));
            }
        }
        index += 1;
    }
    root.map(PathBuf::from).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "kururu25-mcp requires --root PATH",
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_a_root() {
        assert!(parse_root(&[]).is_err());
        assert_eq!(
            parse_root(&["--root".to_owned(), ".".to_owned()]).unwrap(),
            PathBuf::from(".")
        );
    }
}
