//! Shared helpers for tests that compare sprite-core against a locally installed Aseprite.
//!
//! Aseprite is a local test reference only. Every helper here degrades to "skip" when the binary
//! is not found, so these tests pass in CI without it.

#![allow(dead_code)]

use sprite_core::{canvas::CanvasBuffer, codecs::png_atlas::decode_png_canvas};
use std::{
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};

const DEFAULT_ASEPRITE: &str = "/Users/aaron/.local/bin/aseprite";
const DEFAULT_CORPUS: &str = "/Users/aaron/code/janelda/assets/aseprite";

/// Locates the Aseprite binary: `$ASEPRITE`, then the default local install, then `which aseprite`.
pub fn aseprite_bin() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("ASEPRITE") {
        let p = PathBuf::from(p);
        if p.is_file() {
            return Some(p);
        }
    }
    let default = PathBuf::from(DEFAULT_ASEPRITE);
    if default.is_file() {
        return Some(default);
    }
    let out = Command::new("which").arg("aseprite").output().ok()?;
    if !out.status.success() {
        return None;
    }
    let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if path.is_empty() {
        None
    } else {
        Some(PathBuf::from(path))
    }
}

/// Prints `SKIP: aseprite not found` and returns from the calling test when Aseprite is missing.
#[macro_export]
macro_rules! skip_without_aseprite {
    () => {
        if $crate::compat::aseprite_bin().is_none() {
            println!("SKIP: aseprite not found");
            return;
        }
    };
}

/// Creates a fresh, empty temporary directory for one compat test step.
pub fn unique_temp_dir() -> PathBuf {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "sprite-compat-{}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed),
        nanos
    ));
    std::fs::create_dir_all(&dir).expect("create compat temp dir");
    dir
}

/// Parses the frame number out of a `f{frame}.png` file name, tolerating padding and any base.
fn frame_number(path: &Path) -> Option<usize> {
    let stem = path.file_stem()?.to_str()?;
    let digits: String = stem.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        Some(0)
    } else {
        digits.parse().ok()
    }
}

/// How long one Aseprite invocation may run before it is treated as hung: `$ASEPRITE_TIMEOUT_SECS`,
/// default 60.
pub fn aseprite_timeout() -> Duration {
    let secs = std::env::var("ASEPRITE_TIMEOUT_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(60);
    Duration::from_secs(secs)
}

/// Runs `cmd` (an Aseprite invocation) and collects its output like `Command::output`, but gives
/// up after `aseprite_timeout()`: the child is killed through its own handle (no other process is
/// touched) and the error names the hung command line.
pub fn run_aseprite(cmd: Command) -> Result<Output, String> {
    run_with_timeout(cmd, aseprite_timeout())
}

/// `run_aseprite` with an explicit limit.
pub fn run_with_timeout(mut cmd: Command, limit: Duration) -> Result<Output, String> {
    let line = format!("{:?}", cmd);
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("failed to run {line}: {e}"))?;
    // Drain both pipes on their own threads so a chatty child cannot block on a full pipe.
    let drain = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut p) = pipe {
                let _ = p.read_to_end(&mut buf);
            }
            buf
        })
    };
    let out = drain(child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let err = drain(child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if start.elapsed() >= limit => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "aseprite timed out after {}s and was stopped (set ASEPRITE_TIMEOUT_SECS to change the limit): {line}",
                    limit.as_secs()
                ));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => return Err(format!("failed to wait for {line}: {e}")),
        }
    };
    Ok(Output { status, stdout: out.join().unwrap_or_default(), stderr: err.join().unwrap_or_default() })
}

/// Renders every frame of `file` with Aseprite (`-b <file> --save-as <tmp>/f{frame}.png`) and
/// decodes the PNGs in frame order.
pub fn aseprite_render_frames(file: &Path) -> Vec<CanvasBuffer> {
    let bin = aseprite_bin().expect("aseprite_render_frames called without aseprite");
    let dir = unique_temp_dir();
    let pattern = dir.join("f{frame}.png");
    let mut cmd = Command::new(&bin);
    cmd.arg("-b").arg(file).arg("--save-as").arg(&pattern);
    let output = run_aseprite(cmd).unwrap_or_else(|e| panic!("{e}"));
    assert!(
        output.status.success(),
        "aseprite failed on {}: {}",
        file.display(),
        String::from_utf8_lossy(&output.stderr)
    );

    let mut pngs: Vec<(usize, PathBuf)> = std::fs::read_dir(&dir)
        .expect("read compat temp dir")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|ext| ext == "png"))
        .map(|p| (frame_number(&p).expect("frame number in png name"), p))
        .collect();
    pngs.sort_by_key(|(n, _)| *n);

    let frames = pngs
        .iter()
        .map(|(_, p)| {
            let bytes = std::fs::read(p).expect("read aseprite png");
            decode_png_canvas(&bytes).unwrap_or_else(|e| panic!("decode {}: {e:?}", p.display()))
        })
        .collect();
    let _ = std::fs::remove_dir_all(&dir);
    frames
}

/// Compares two canvases and returns a human-readable diff summary, or `None` when they match.
/// Pixels with alpha 0 on both sides compare equal regardless of RGB.
pub fn canvas_diff(ours: &CanvasBuffer, theirs: &CanvasBuffer) -> Option<String> {
    if ours.width() != theirs.width() || ours.height() != theirs.height() {
        return Some(format!(
            "size mismatch: ours {}x{}, theirs {}x{}",
            ours.width(),
            ours.height(),
            theirs.width(),
            theirs.height()
        ));
    }
    let width = ours.width() as usize;
    let mut first = Vec::new();
    let mut total = 0usize;
    for (i, (a, b)) in ours
        .raw_rgba()
        .chunks_exact(4)
        .zip(theirs.raw_rgba().chunks_exact(4))
        .enumerate()
    {
        if a == b || (a[3] == 0 && b[3] == 0) {
            continue;
        }
        total += 1;
        if first.len() < 10 {
            first.push(format!("({}, {}, {:?}, {:?})", i % width, i / width, a, b));
        }
    }
    if total == 0 {
        None
    } else {
        Some(format!(
            "{total} differing pixels; first: {}",
            first.join(" ")
        ))
    }
}

/// Panics with the first 10 differing pixels `(x, y, ours, theirs)` and the total diff count.
pub fn assert_canvas_eq(ours: &CanvasBuffer, theirs: &CanvasBuffer, label: &str) {
    if let Some(diff) = canvas_diff(ours, theirs) {
        panic!("{label}: {diff}");
    }
}

fn aseprite_files_in(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                e.eq_ignore_ascii_case("aseprite") || e.eq_ignore_ascii_case("ase")
            })
        })
        .collect();
    files.sort();
    files
}

/// The committed, generated fixtures in `tests/fixtures/aseprite`.
pub fn fixtures() -> Vec<PathBuf> {
    aseprite_files_in(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/aseprite"))
}

/// Real-world files read in place from `$SPRITE_COMPAT_CORPUS` (default: the janelda assets).
/// Empty when the directory is missing.
pub fn corpus() -> Vec<PathBuf> {
    let dir = std::env::var_os("SPRITE_COMPAT_CORPUS")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_CORPUS));
    aseprite_files_in(&dir)
}

/// Opens `src` in Aseprite and saves it as `dst` (`aseprite -b <src> --save-as <dst>`). Returns
/// stderr when Aseprite exits with an error.
pub fn aseprite_resave(src: &Path, dst: &Path) -> Result<(), String> {
    let bin = aseprite_bin().expect("aseprite_resave called without aseprite");
    let mut cmd = Command::new(&bin);
    cmd.arg("-b").arg(src).arg("--save-as").arg(dst);
    let output = run_aseprite(cmd)?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned());
    }
    if !dst.is_file() {
        return Err(format!("aseprite did not write {}", dst.display()));
    }
    Ok(())
}
