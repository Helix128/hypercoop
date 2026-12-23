pub mod blueprints;
pub mod config;
pub mod contracts;
pub mod dispatch;
pub mod glossary;
pub mod graph;
pub mod local_board;
pub mod local_server;
pub mod machine;
pub mod session_client;
pub mod session_connect;
pub mod session_server;
pub mod session_store;
pub mod specs;
pub mod state;
pub mod usage;
pub mod worktree;

#[derive(Debug, PartialEq, Eq)]
pub struct Diagnostic<'a> {
    pub file: &'a str,
    pub line: usize,
    pub message: String,
}

impl std::fmt::Display for Diagnostic<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}: {}", self.file, self.line, self.message)
    }
}
