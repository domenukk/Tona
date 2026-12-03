//! Command-line entrypoint for [`tona_compiler`].

use std::{env, fs::File, io::Read};

fn main() -> Result<(), String> {
    let args: Vec<String> = env::args().collect();
    if args.len() < 3 {
        return Err("Usage: tona-compiler <input.json> <output.o>".into());
    }

    let input_path = &args[1];
    let output_path = &args[2];

    let mut file = File::open(input_path).map_err(|e| e.to_string())?;
    let mut json_str = String::new();
    file.read_to_string(&mut json_str)
        .map_err(|e| e.to_string())?;

    let target = args
        .get(3)
        .cloned()
        .unwrap_or_else(|| target_lexicon::HOST.to_string());

    tona_compiler::compile_patch(&json_str, output_path, &target)?;

    println!("Compiled {input_path} -> {output_path}");

    Ok(())
}
