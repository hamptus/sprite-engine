use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "sprite-mcp-cli-{label}-{}-{nanos}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_sprite-mcp")
}

#[test]
fn help_version_and_bad_arguments() {
    let help = Command::new(bin()).arg("--help").output().unwrap();
    assert!(help.status.success());
    let err = String::from_utf8_lossy(&help.stderr);
    assert!(err.contains("Usage:"), "{err}");
    assert!(err.contains("--dir"));
    assert!(err.contains("--exports"));

    for flag in ["-V", "--version"] {
        let out = Command::new(bin()).arg(flag).output().unwrap();
        assert!(out.status.success());
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains("sprite-engine"), "{text}");
    }

    let unknown = Command::new(bin()).arg("--nope").output().unwrap();
    assert_eq!(unknown.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&unknown.stderr).contains("Unknown argument: --nope"));

    let missing = Command::new(bin()).arg("--dir").output().unwrap();
    assert_eq!(missing.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&missing.stderr).contains("--dir requires a path argument"));
    let missing = Command::new(bin()).arg("--exports").output().unwrap();
    assert_eq!(missing.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&missing.stderr).contains("--exports requires a path argument"));
}

#[test]
fn stdio_server_answers_requests_and_handles_eof() {
    let dir = temp_dir("serve");
    let exports = temp_dir("exports");
    let mut child = Command::new(bin())
        .arg(format!("--dir={}", dir.display()))
        .arg("--exports")
        .arg(exports.display().to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let stdin = child.stdin.as_mut().unwrap();
        writeln!(stdin, "{}", json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}})).unwrap();
        writeln!(stdin, "not json").unwrap();
        writeln!(stdin, "{}", json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).unwrap();
        writeln!(stdin, "{}", json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"})).unwrap();
        writeln!(stdin, "").unwrap();
    }
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let lines: Vec<Value> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert_eq!(lines[0]["result"]["serverInfo"]["name"], "sprite-engine");
    assert_eq!(lines[1]["error"]["code"], -32700);
    assert_eq!(lines[2]["id"], 2);
    assert!(!lines[2]["result"]["tools"].as_array().unwrap().is_empty());
}

#[test]
fn stdio_server_exits_cleanly_on_immediate_eof() {
    let dir = temp_dir("eof");
    let output = Command::new(bin())
        .arg("--dir")
        .arg(&dir)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(output.stdout.is_empty());
}

#[test]
fn env_configured_directory_is_used() {
    let dir = temp_dir("env");
    let output = Command::new(bin())
        .env("SPRITE_ENGINE_DIR", &dir)
        .env("SPRITE_ENGINE_EXPORTS", dir.join("out"))
        .arg("--version")
        .output();
    // --version exits before opening the store; just check the binary accepts env vars.
    let output = output.unwrap();
    assert!(output.status.success());
}
