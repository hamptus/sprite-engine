//! WebAssembly bindings for SpriteStudio.

use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub fn engine_version() -> String {
    sprite_core::ENGINE_VERSION.to_string()
}
