#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChunkerConfig {
    pub target_max_lines: usize,
    pub overlap_lines: usize,
    pub max_identifiers: usize,
    pub max_imports: usize,
}

impl Default for ChunkerConfig {
    fn default() -> Self {
        Self {
            target_max_lines: 220,
            overlap_lines: 12,
            max_identifiers: 512,
            max_imports: 64,
        }
    }
}
