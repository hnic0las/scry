//! Core of Scry.
//!
//! Every front end (the `git-scry` CLI, the MCP server, the SwiftUI app and a
//! later TUI) builds on this crate. It owns all state and logic and must stay
//! free of platform-specific code (vault decision 0003).

pub mod advice;
pub mod agent_review;
pub mod agent_setup;
pub mod asks;
pub mod blame;
pub mod bounded;
pub mod branch_review;
pub mod catalog;
pub mod cli_link;
pub mod command;
pub mod comments;
pub mod commit_changes;
pub mod commit_message;
pub mod conflict;
pub mod diff;
pub mod difftool;
pub mod file_blame;
pub mod git;
pub mod highlight;
pub mod history;
pub mod indent;
pub mod last_review;
pub mod layout;
pub mod line_asks;
pub mod lockfile;
pub mod markdown;
pub mod merge_graph;
pub mod mergetool;
pub mod noise;
pub mod notebook;
pub mod operation;
pub mod overview;
pub mod pbxproj;
pub mod presentation;
pub mod pull_request;
pub mod rebase_plan;
pub mod records;
pub mod resolution;
pub mod resolved;
pub mod review;
pub mod session;
pub mod store;
pub mod syntax;
pub mod theme;
pub mod viewed;
pub mod words;
