//! Pure-Rust pixel art and animation core for the sprite engine.

pub mod blend;
pub mod canvas;
pub mod codecs;
pub mod color;
pub mod document;
pub mod error;
pub mod fx;
pub mod history;
pub mod palette;
pub mod selection;
pub mod tilemap;
pub mod tools;
pub mod transform;
pub mod userdata;

pub const ENGINE_VERSION: &str = env!("CARGO_PKG_VERSION");
