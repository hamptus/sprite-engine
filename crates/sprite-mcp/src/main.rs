//! CLI entrypoint for the native local `sprite-mcp` stdio server.

use sprite_mcp::protocol::serve_stdio;
use sprite_mcp::store::{LocalStore, StoreConfig};
use sprite_mcp::tools::{SERVER_NAME, SERVER_VERSION};
use std::env;
use std::io::{self, BufReader, BufWriter};
use std::path::PathBuf;
use std::process::ExitCode;

fn print_usage() {
    eprintln!(
        "{SERVER_NAME} {SERVER_VERSION} (native Rust stdio MCP server)\n\
         \n\
         Usage:\n\
           sprite-mcp [--dir <path>] [--exports <path>]\n\
         \n\
         Options:\n\
           --dir <path>      Folder for .aseprite files and state (env: SPRITE_ENGINE_DIR, default: ./sprites)\n\
           --exports <path>  Folder for exported files (env: SPRITE_ENGINE_EXPORTS, default: <dir>/exports)\n\
           -h, --help        Show this help\n\
           -V, --version     Show version"
    );
}

fn parse_args() -> Result<Option<StoreConfig>, String> {
    let mut dir: Option<PathBuf> = env::var_os("SPRITE_ENGINE_DIR").map(PathBuf::from);
    let mut exports: Option<PathBuf> = env::var_os("SPRITE_ENGINE_EXPORTS").map(PathBuf::from);

    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print_usage();
                return Ok(None);
            }
            "-V" | "--version" => {
                println!("{SERVER_NAME} {SERVER_VERSION}");
                return Ok(None);
            }
            "--dir" => {
                let val = args
                    .next()
                    .ok_or_else(|| "--dir requires a path argument".to_owned())?;
                dir = Some(PathBuf::from(val));
            }
            "--exports" => {
                let val = args
                    .next()
                    .ok_or_else(|| "--exports requires a path argument".to_owned())?;
                exports = Some(PathBuf::from(val));
            }
            other if other.starts_with("--dir=") => {
                dir = Some(PathBuf::from(&other["--dir=".len()..]));
            }
            other if other.starts_with("--exports=") => {
                exports = Some(PathBuf::from(&other["--exports=".len()..]));
            }
            other => {
                return Err(format!("Unknown argument: {other}"));
            }
        }
    }

    let dir = dir.unwrap_or_else(|| PathBuf::from("./sprites"));
    Ok(Some(StoreConfig::new(dir, exports)))
}

fn main() -> ExitCode {
    let config = match parse_args() {
        Ok(Some(cfg)) => cfg,
        Ok(None) => return ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("error: {msg}");
            print_usage();
            return ExitCode::from(2);
        }
    };

    let mut store = match LocalStore::open(config) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("error: failed to open local sprite store: {}", e.message);
            return ExitCode::FAILURE;
        }
    };

    let stdin = io::stdin();
    let stdout = io::stdout();
    let reader = BufReader::new(stdin.lock());
    let writer = BufWriter::new(stdout.lock());

    if let Err(e) = serve_stdio(&mut store, reader, writer) {
        eprintln!("error: stdio transport failed: {e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
