//! Native local stdio MCP server for the Rust sprite-engine.
//!
//! Runs `sprite-engine` directly in-process (no WASM, no Node, no Cloudflare Worker), persists
//! sprites as real `.aseprite` files on disk with atomic writes, and exposes the 10 MCP tools
//! over newline-delimited JSON-RPC 2.0 on stdin/stdout.

pub mod protocol;
pub mod store;
pub mod tools;
