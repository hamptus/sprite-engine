//! Prints the engine's JSON Schema. Regenerate the committed copy with
//! `cargo run -p sprite-engine --bin gen_schema > schema/engine.schema.json`.

fn main() {
    print!("{}", sprite_engine::schema::engine_schema_json());
}
