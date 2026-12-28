use std::fs;
use std::path::PathBuf;

use anyhow::Result;
use clap::Args;
use image::{ImageBuffer, Rgb};

#[derive(Args)]
pub struct ImagesArgs {
    #[arg(long)]
    out: PathBuf,

    #[arg(long, default_value_t = 32)]
    count: usize,

    #[arg(long, default_value_t = 1600)]
    width: u32,

    #[arg(long, default_value_t = 1200)]
    height: u32,
}

pub fn generate(args: &ImagesArgs) -> Result<()> {
    let ImagesArgs {
        ref out,
        count,
        width,
        height,
    } = *args;

    fs::create_dir_all(out)?;

    for index in 0..count {
        let mut state = 0x9E3779B97F4A7C15u64 ^ (index as u64 + 1).wrapping_mul(0xBF58476D1CE4E5B9);

        let image: ImageBuffer<Rgb<u8>, Vec<u8>> = ImageBuffer::from_fn(width, height, |x, y| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;

            let noise = (state & 0x1F) as u8;

            Rgb([
                ((x * 255 / width) as u8).wrapping_add(noise),
                ((y * 255 / height) as u8).wrapping_add(noise),
                (((x + y) * 255 / (width + height)) as u8).wrapping_add(noise),
            ])
        });

        image.save(out.join(format!("img-{index:04}.png")))?;
    }

    println!("wrote {count} images ({width}x{height}) to {}", out.display());

    Ok(())
}
