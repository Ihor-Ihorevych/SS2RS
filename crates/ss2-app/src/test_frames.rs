//! Offscreen frames of real levels for the data-gated tests (T09-106, T09-107): a level screenshot
//! decoded to pixels, and a pixel difference. Setting `SS2_FRAMES_OUT` to a folder also keeps each PNG
//! there to look at.

use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// One test at a time may own a GPU device. Tests that make and destroy devices while others do
/// the same in this process hung the whole run: the parallel unit tests stopped for hours with
/// the game data present, every test thread among them, those that touch no GPU too (the test
/// threads could no longer start or end). `ss2-render`'s own tests hold the same kind of lock
/// (`gpu_test_guard`). **Every test that creates a renderer, directly or through a level
/// screenshot, takes this first**, so that it is released after the renderer is dropped. Not
/// reentrant: never taken in a helper.
pub(crate) fn gpu_guard() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Decode a PNG written by `take_level_screenshot` to its RGBA bytes.
pub(crate) fn read_png(path: &Path) -> Vec<u8> {
    let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).unwrap()));
    let mut reader = decoder.read_info().unwrap();
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut pixels).unwrap();
    pixels.truncate(info.buffer_size());
    pixels
}

/// How many pixels differ by more than a little in any channel.
pub(crate) fn differing_pixels(a: &[u8], b: &[u8]) -> usize {
    assert_eq!(a.len(), b.len());
    (0..a.len())
        .step_by(4)
        .filter(|&i| (0..4).any(|c| a[i + c].abs_diff(b[i + c]) > 16))
        .count()
}

/// The RGB of pixel (`x`, `y`) of an RGBA image `width` wide.
pub(crate) fn pixel(pixels: &[u8], width: u32, x: u32, y: u32) -> [u8; 3] {
    let i = ((y * width + x) * 4) as usize;
    [pixels[i], pixels[i + 1], pixels[i + 2]]
}

/// A shot of `level` at `size` with `view`; `None` when there is no GPU adapter.
pub(crate) fn shot_view(
    level: &str,
    name: &str,
    size: (u32, u32),
    view: crate::cli::LevelView,
) -> Option<Vec<u8>> {
    use ss2_render::{RenderError, Renderer};
    match Renderer::new_offscreen((16, 16)) {
        Err(RenderError::NoAdapter(reason)) => {
            eprintln!("SKIPPED (no GPU adapter): {reason}");
            return None;
        }
        Err(e) => panic!("{e}"),
        Ok(_) => {}
    }
    let temp = tempfile::tempdir().unwrap();
    let dir = std::env::var_os("SS2_FRAMES_OUT")
        .map_or_else(|| temp.path().to_path_buf(), std::path::PathBuf::from);
    let out = dir.join(format!("{name}.png"));
    crate::level_session::take_level_screenshot(level, &out, size, None, None, view).unwrap();
    Some(read_png(&out))
}
