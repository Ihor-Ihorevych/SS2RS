//! The texture of the example mod `examples/mods/HelloMod` (T13-010): it is made here, byte for
//! byte, so that nobody has to believe it is hand-edited game content, and it is read back by the
//! tool the modder tutorial uses (`asset-export tex`).

#[path = "../src/fixtures.rs"]
#[allow(dead_code)]
mod fixtures;

use std::path::PathBuf;
use std::process::Command;

const TEXTURE: &str = "examples/mods/HelloMod/Content/HelloMod/Textures/Checker.tex";

/// An 8 x 8 24-bit texture: a checkerboard of 2 x 2 pixel squares, orange and dark blue.
fn checker_file() -> Vec<u8> {
    let mut px = Vec::new();
    for y in 0..8u8 {
        for x in 0..8u8 {
            if (x / 2 + y / 2) % 2 == 0 {
                px.extend([0x20, 0x90, 0xF0]); // B, G, R: orange
            } else {
                px.extend([0x60, 0x20, 0x10]); // B, G, R: dark blue
            }
        }
    }
    fixtures::texture_file(8, 8, 0x20, 0, (0x50, 0x50), &px)
}

fn texture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(TEXTURE)
}

/// The committed file is exactly what the builder makes. `UPDATE_FIXTURES=1 cargo test -p
/// asset-export --test example_mod` rewrites it.
#[test]
fn the_example_mods_texture_is_what_the_builder_makes() {
    let bytes = checker_file();
    let path = texture_path();
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &bytes).unwrap();
    }
    let on_disk = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    assert_eq!(on_disk, bytes, "{TEXTURE} differs from its builder");
    assert!(bytes.len() < 256 * 1024);
}

/// The tutorial's command works on it and gives the picture the builder describes.
#[test]
fn asset_export_turns_the_example_texture_into_an_8x8_png() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("checker.png");
    let status = Command::new(env!("CARGO_BIN_EXE_asset-export"))
        .args(["tex", texture_path().to_str().unwrap(), "-o"])
        .arg(&out)
        .status()
        .unwrap();
    assert!(status.success());
    let mut reader = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&out).unwrap()))
        .read_info()
        .unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    assert_eq!((info.width, info.height), (8, 8));
    // Pixel (0, 0) is orange, pixel (2, 0) dark blue; the PNG is RGB.
    assert_eq!(&buf[0..3], [0xF0, 0x90, 0x20]);
    assert_eq!(&buf[6..9], [0x10, 0x20, 0x60]);
}

/// `png2tex --format rgb` writes the example's texture back from its own PNG, byte for byte.
#[test]
fn png2tex_gives_the_example_texture_back_from_its_png() {
    let dir = tempfile::tempdir().unwrap();
    let (png, tex) = (
        dir.path().join("checker.png"),
        dir.path().join("checker.tex"),
    );
    let run = |args: &[&std::ffi::OsStr]| {
        let status = Command::new(env!("CARGO_BIN_EXE_asset-export"))
            .args(args)
            .status()
            .unwrap();
        assert!(status.success());
    };
    let source = texture_path();
    run(&["tex".as_ref(), source.as_ref(), "-o".as_ref(), png.as_ref()]);
    run(&[
        "png2tex".as_ref(),
        png.as_ref(),
        "-o".as_ref(),
        tex.as_ref(),
        "--format".as_ref(),
        "rgb".as_ref(),
    ]);
    assert_eq!(std::fs::read(tex).unwrap(), checker_file());
}

/// The sound of the second example mod, `examples/mods/HelloSound`: it replaces the menu's select
/// sound.
const BEEP: &str = "examples/mods/HelloSound/Content/SeriousSam2/Sounds/Menu/select2.wav";

/// A 0.15 s two-note beep, 16-bit mono at 22050 Hz: a triangle wave that fades out. Whole numbers
/// only, so every machine makes the same bytes.
fn beep_file() -> Vec<u8> {
    const RATE: u32 = 22_050;
    const COUNT: i32 = 3_308;
    let mut data = Vec::new();
    for i in 0..COUNT {
        // Samples per period: 660 Hz, then 880 Hz.
        let period = if i < COUNT / 2 { 33 } else { 25 };
        let phase = i % period;
        let triangle = (phase.min(period - phase) * 4 - period) * 12_000 / period;
        data.extend(((triangle * (COUNT - i) / COUNT) as i16).to_le_bytes());
    }
    let mut out = b"RIFF".to_vec();
    out.extend((36 + data.len() as u32).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend(1u16.to_le_bytes()); // PCM
    out.extend(1u16.to_le_bytes()); // mono
    out.extend(RATE.to_le_bytes());
    out.extend((RATE * 2).to_le_bytes());
    out.extend(2u16.to_le_bytes());
    out.extend(16u16.to_le_bytes());
    out.extend(b"data");
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(data);
    out
}

#[test]
fn the_sound_mods_beep_is_what_the_builder_makes_and_the_engine_plays_it() {
    let bytes = beep_file();
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(BEEP);
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &bytes).unwrap();
    }
    let on_disk = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    assert_eq!(on_disk, bytes, "{BEEP} differs from its builder");
    let sound = ss2_audio::decode::decode(&on_disk).unwrap();
    assert_eq!((sound.channels, sound.rate), (1, 22_050));
}
