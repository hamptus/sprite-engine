//! Encodes every compat fixture and corpus file with sprite-core, then checks that Aseprite renders
//! our file exactly like our own compositor and can re-save it without losing metadata. Skips when
//! Aseprite is not installed.

mod compat;

use compat::{aseprite_render_frames, aseprite_resave, canvas_diff, corpus, fixtures, unique_temp_dir};
use sprite_core::{
    codecs::aseprite::{decode_aseprite, encode_aseprite},
    document::Document,
};
use std::{fmt::Debug, panic::AssertUnwindSafe, path::Path};

/// The metadata that must survive an Aseprite re-save of our file, with ids left out because
/// they are allocated by the decoder.
#[derive(Debug, PartialEq)]
struct Metadata {
    layer_names: Vec<String>,
    durations: Vec<u16>,
    tags: Vec<String>,
    slices: Vec<String>,
    user_data: Vec<String>,
}

fn dbg_all<T: Debug>(items: impl IntoIterator<Item = T>) -> Vec<String> {
    items.into_iter().map(|t| format!("{t:?}")).collect()
}

fn metadata(doc: &Document) -> Metadata {
    let mut user_data = vec![format!("sprite {:?}", doc.user_data)];
    for layer in doc.layers() {
        user_data.push(format!("layer {} {:?}", layer.name, layer.user_data));
        for (frame, cel) in layer.cels.iter().enumerate() {
            if !cel.user_data.is_empty() {
                user_data.push(format!("cel {} {frame} {:?}", layer.name, cel.user_data));
            }
        }
    }
    for tileset in doc.tilesets() {
        user_data.push(format!(
            "tileset {} {:?} {:?}",
            tileset.name, tileset.user_data, tileset.tile_user_data
        ));
    }
    let slices = dbg_all(doc.slices().iter().map(|s| {
        (&s.name, s.color, &s.key, s.key_frame, &s.later_keys, &s.user_data)
    }));
    Metadata {
        layer_names: doc.layers().iter().map(|l| l.name.clone()).collect(),
        durations: doc.frames().iter().map(|f| f.duration_ms).collect(),
        tags: dbg_all(doc.tags().iter().map(|t| {
            (&t.name, t.from, t.to, t.direction, t.color, t.repeat, &t.user_data)
        })),
        slices,
        user_data,
    }
}

/// Returns `None` when Aseprite renders and re-saves our encoding of `path` faithfully, otherwise
/// a summary of every problem found.
fn check_file(path: &Path) -> Option<String> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let bytes = std::fs::read(path).expect("read aseprite file");
        let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or("compat");
        let doc = match decode_aseprite(name, &bytes) {
            Ok(doc) => doc,
            Err(e) => return Some(format!("decode error: {e:?}")),
        };
        let encoded = match encode_aseprite(&doc) {
            Ok(b) => b,
            Err(e) => return Some(format!("encode error: {e:?}")),
        };
        let dir = unique_temp_dir();
        let ours_path = dir.join("ours.aseprite");
        std::fs::write(&ours_path, &encoded).expect("write encoded file");

        let mut problems = Vec::new();
        let theirs = aseprite_render_frames(&ours_path);
        if doc.frame_count() != theirs.len() {
            problems.push(format!(
                "frame count: ours {}, aseprite {}",
                doc.frame_count(),
                theirs.len()
            ));
        }
        for (i, reference) in theirs.iter().enumerate().take(doc.frame_count()) {
            if let Some(diff) = canvas_diff(&doc.composite_frame(i, false), reference) {
                problems.push(format!("frame {i}: {diff}"));
            }
        }

        let resaved_path = dir.join("resaved.aseprite");
        match aseprite_resave(&ours_path, &resaved_path) {
            Err(e) => problems.push(format!("aseprite re-save failed: {e}")),
            Ok(()) => {
                let resaved_bytes = std::fs::read(&resaved_path).expect("read resaved file");
                match decode_aseprite(name, &resaved_bytes) {
                    Err(e) => problems.push(format!("decode of re-saved file failed: {e:?}")),
                    Ok(resaved) => {
                        // Aseprite 1.3.18 reverses the slice order every time it loads and
                        // re-saves a file (its own files included), so the re-saved slices must be
                        // exactly ours reversed.
                        let mut want = metadata(&doc);
                        want.slices.reverse();
                        let got = metadata(&resaved);
                        if want != got {
                            problems.push(format!(
                                "metadata changed by aseprite re-save:\n      ours    {want:?}\n      resaved {got:?}"
                            ));
                        }
                    }
                }
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
        if problems.is_empty() {
            None
        } else {
            Some(problems.join("\n    "))
        }
    }));
    match result {
        Ok(outcome) => outcome,
        Err(panic) => {
            let msg = panic
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_else(|| "unknown panic".into());
            Some(format!("panicked: {msg}"))
        }
    }
}

#[test]
fn reencoded_file_renders_identically_in_aseprite() {
    skip_without_aseprite!();

    let files: Vec<_> = fixtures().into_iter().chain(corpus()).collect();
    assert!(!files.is_empty(), "no compat fixtures found");

    let failures: Vec<String> = files
        .iter()
        .filter_map(|path| check_file(path).map(|p| format!("FAIL {}:\n    {p}", path.display())))
        .collect();

    println!("compat_write: {} files checked", files.len());
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}
