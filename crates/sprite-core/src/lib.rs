//! SpriteStudio pure-Rust core pixel art & animation engine.

pub mod blend;
pub mod canvas;
pub mod color;
pub mod document;
pub mod error;
pub mod palette;
pub mod tilemap;

pub const ENGINE_VERSION: &str = env!("CARGO_PKG_VERSION");
