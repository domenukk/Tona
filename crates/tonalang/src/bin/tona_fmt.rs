//! `tona-fmt` CLI binary.
//!
//! Usage:
//!   tona-fmt <file.tona|dir>...           # Formats files (or directories recursively) in-place
//!   tona-fmt --check <file.tona|dir>...   # Checks if files are formatted (exit code 0 = green, 1 = diff)
//!   tona-fmt --fix <file.tona|dir>...     # Rewrites deprecated spellings and formats

use std::{
    collections::BTreeSet,
    env, fs,
    path::{Path, PathBuf},
    process,
};

use tonalang::formatter::{tona_fmt, tona_fmt_fix};

const TONA_EXTENSION: &str = "tona";
const SKIP_DIRS: [&str; 5] = ["target", "node_modules", ".git", ".dart_tool", "build"];
const CRLF: &str = "\r\n";
const LF: &str = "\n";

fn print_usage() {
    println!(
        "Usage: tona-fmt [OPTIONS] <file.tona|dir>...\n\
         \n\
         Canonical Tona code formatter.\n\
         \n\
         Options:\n\
         \x20 --check       Check whether files are canonically formatted (exit 1 on diff)\n\
         \x20 --fix         Rewrite deprecated spellings to canonical SPEC.md form and format\n\
         \x20 -h, --help    Print this help message and exit\n\
         \x20 -V, --version Print version information and exit"
    );
}

fn collect_tona_files_recursive(dir: &Path, out: &mut BTreeSet<PathBuf>) -> Result<(), String> {
    let entries = fs::read_dir(dir)
        .map_err(|err| format!("Error reading directory '{}': {err}", dir.display()))?;
    let mut children: Vec<PathBuf> = Vec::new();
    for entry in entries {
        let entry =
            entry.map_err(|err| format!("Error reading entry in '{}': {err}", dir.display()))?;
        children.push(entry.path());
    }
    children.sort();
    for path in children {
        if path.is_dir() {
            let skip = path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|name| SKIP_DIRS.contains(&name));
            if !skip {
                collect_tona_files_recursive(&path, out)?;
            }
        } else if path.extension().and_then(|ext| ext.to_str()) == Some(TONA_EXTENSION) {
            out.insert(path);
        }
    }
    Ok(())
}

fn main() {
    let args: Vec<String> = env::args().collect();
    if args.len() < 2 {
        eprintln!("Usage: tona-fmt [--check] [--fix] <file.tona|dir>...");
        process::exit(1);
    }

    let mut check_mode = false;
    let mut fix_mode = false;
    let mut end_of_options = false;
    let mut input_paths: Vec<&str> = Vec::new();

    for arg in &args[1..] {
        if end_of_options {
            input_paths.push(arg.as_str());
            continue;
        }
        match arg.as_str() {
            "-h" | "--help" => {
                print_usage();
                process::exit(0);
            }
            "-V" | "--version" => {
                println!("tona-fmt {}", env!("CARGO_PKG_VERSION"));
                process::exit(0);
            }
            "--check" => check_mode = true,
            "--fix" => fix_mode = true,
            "--" => end_of_options = true,
            s if s.starts_with('-') => {
                eprintln!("Error: unknown option '{arg}'");
                eprintln!("Usage: tona-fmt [--check] [--fix] <file.tona|dir>...");
                process::exit(1);
            }
            path => input_paths.push(path),
        }
    }

    if input_paths.is_empty() {
        eprintln!("Error: no input file specified (pass one or more .tona files or directories)");
        process::exit(1);
    }

    let mut had_failure = false;
    let mut files = BTreeSet::new();
    for raw_path in input_paths {
        let path = Path::new(raw_path);
        if path.is_dir() {
            if let Err(err) = collect_tona_files_recursive(path, &mut files) {
                eprintln!("{err}");
                had_failure = true;
            }
        } else {
            files.insert(path.to_path_buf());
        }
    }

    for path in files {
        let display = path.display();
        let content = match fs::read_to_string(&path) {
            Ok(content) => content,
            Err(err) => {
                eprintln!("Error reading file '{display}': {err}");
                had_failure = true;
                continue;
            }
        };

        let formatted = if fix_mode {
            tona_fmt_fix(&content)
        } else {
            tona_fmt(&content)
        };

        // Line endings are not part of canonical style: a `CRLF` checkout of a canonical file is
        // formatted, and a rewrite keeps the line endings the file already uses.
        let source_uses_crlf = content.contains(CRLF);
        let content_lf = content.replace(CRLF, LF);
        let formatted_lf = formatted.replace(CRLF, LF);
        let is_canonical = content_lf == formatted_lf;

        if check_mode {
            if is_canonical {
                println!("File '{display}' is formatted correctly.");
            } else {
                eprintln!("File '{display}' is not formatted according to Tona canonical style.");
                had_failure = true;
            }
            continue;
        }
        if is_canonical {
            println!("File '{display}' is already formatted.");
            continue;
        }
        let output = if source_uses_crlf {
            formatted_lf.replace(LF, CRLF)
        } else {
            formatted_lf
        };
        if let Err(err) = fs::write(&path, &output) {
            eprintln!("Error writing formatted output to '{display}': {err}");
            had_failure = true;
        } else {
            println!("Formatted '{display}' successfully.");
        }
    }

    if had_failure {
        process::exit(1);
    }
}
