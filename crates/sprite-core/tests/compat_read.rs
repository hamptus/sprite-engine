//! Reads every compat fixture and corpus file with sprite-core and compares each composited frame
//! with Aseprite's own render. Skips when Aseprite is not installed.

mod compat;

use compat::{aseprite_render_frames, canvas_diff, corpus, fixtures};
use sprite_core::codecs::aseprite::decode_aseprite;
use std::{panic::AssertUnwindSafe, path::Path};

/// Returns `None` when every frame matches Aseprite, otherwise a summary of the mismatch.
fn compare_file(path: &Path) -> Option<String> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let bytes = std::fs::read(path).expect("read aseprite file");
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("compat");
        let doc = match decode_aseprite(name, &bytes) {
            Ok(doc) => doc,
            Err(e) => return Some(format!("decode error: {e:?}")),
        };
        let theirs = aseprite_render_frames(path);
        let mut problems = Vec::new();
        if doc.frame_count() != theirs.len() {
            problems.push(format!(
                "frame count: ours {}, aseprite {}",
                doc.frame_count(),
                theirs.len()
            ));
        }
        for (i, reference) in theirs.iter().enumerate().take(doc.frame_count()) {
            let ours = doc.composite_frame(i, false);
            if let Some(diff) = canvas_diff(&ours, reference) {
                problems.push(format!("frame {i}: {diff}"));
            }
        }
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
fn decoded_composite_matches_aseprite() {
    skip_without_aseprite!();

    let files: Vec<_> = fixtures().into_iter().chain(corpus()).collect();
    assert!(!files.is_empty(), "no compat fixtures found");

    let mismatches: Vec<String> = files
        .iter()
        .filter_map(|path| {
            compare_file(path).map(|diff| format!("MISMATCH {}:\n    {diff}", path.display()))
        })
        .collect();

    println!("compat_read: {} files checked", files.len());
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}
