//! Reads every compat fixture and corpus file with sprite-core and compares each composited frame
//! with Aseprite's own render. Skips when Aseprite is not installed.

mod compat;

use compat::{aseprite_render_frames, canvas_diff, corpus, fixtures};
use sprite_core::codecs::aseprite::decode_aseprite;
use std::{panic::AssertUnwindSafe, path::Path};

/// Files (by file name) that currently do not match Aseprite. They are reported but do not fail
/// the test. This list may only shrink: a listed file that now matches fails the test.
const KNOWN_FAILURES: &[&str] = &[
    "blend_addition.aseprite",
    "blend_color.aseprite",
    "blend_color_burn.aseprite",
    "blend_color_dodge.aseprite",
    "blend_darken.aseprite",
    "blend_difference.aseprite",
    "blend_divide.aseprite",
    "blend_exclusion.aseprite",
    "blend_hard_light.aseprite",
    "blend_hue.aseprite",
    "blend_lighten.aseprite",
    "blend_luminosity.aseprite",
    "blend_multiply.aseprite",
    "blend_normal.aseprite",
    "blend_overlay.aseprite",
    "blend_saturation.aseprite",
    "blend_screen.aseprite",
    "blend_soft_light.aseprite",
    "blend_subtract.aseprite",
    "grayscale.aseprite",
    "groups_nested.aseprite",
];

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

    let mut unexpected = Vec::new();
    let mut known = Vec::new();
    let mut now_passing = Vec::new();
    for path in &files {
        let file_name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        let listed = KNOWN_FAILURES.contains(&file_name);
        match (compare_file(path), listed) {
            (None, false) => {}
            (None, true) => now_passing.push(file_name.to_string()),
            (Some(diff), true) => known.push(format!("{file_name}:\n    {diff}")),
            (Some(diff), false) => unexpected.push(format!("{} :\n    {diff}", path.display())),
        }
    }

    println!("compat_read: {} files checked", files.len());
    for entry in &known {
        println!("KNOWN FAILURE {entry}");
    }

    let mut errors = Vec::new();
    for name in &now_passing {
        errors.push(format!(
            "{name} now matches Aseprite: remove {name} from KNOWN_FAILURES"
        ));
    }
    for entry in &unexpected {
        errors.push(format!("MISMATCH {entry}"));
    }
    assert!(errors.is_empty(), "\n{}", errors.join("\n"));
}
