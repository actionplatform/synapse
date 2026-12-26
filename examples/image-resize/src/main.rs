use std::env;
use std::fs;
use std::path::Path;
use std::process::ExitCode;

use image::imageops::FilterType;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().collect();

    if args.len() != 4 {
        eprintln!("usage: image-resize <in_dir> <out_dir> <width>");
        return ExitCode::from(2);
    }

    let width: u32 = match args[3].parse() {
        Ok(value) => value,
        Err(_) => return ExitCode::from(2),
    };

    match run(Path::new(&args[1]), Path::new(&args[2]), width) {
        Ok(count) => {
            println!("resized {count}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(1)
        }
    }
}

fn run(input: &Path, output: &Path, width: u32) -> Result<usize, Box<dyn std::error::Error>> {
    let mut names: Vec<_> = fs::read_dir(input)?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "png"))
        .collect();

    names.sort();

    for path in &names {
        let source = image::open(path)?;
        let resized = source.resize(width, width, FilterType::Lanczos3);
        let target = output.join(path.file_name().ok_or("missing file name")?);

        resized.save(target)?;
    }

    Ok(names.len())
}
