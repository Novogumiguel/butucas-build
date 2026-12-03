//! The title's pad-button icons, as keyboard keys.

use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;

use std::sync::atomic::{AtomicBool, Ordering};

/// Whether the mouse looks and shoots (`VICTORY_MOUSE=1`): its prompts then show the mouse
/// for the controls it works. Set once by the input module.
static MOUSE: AtomicBool = AtomicBool::new(false);

/// See [`MOUSE`].
pub fn set_mouse(on: bool) {
    MOUSE.store(on, Ordering::Relaxed);
}

/// The key cap's label for the pad control `control` (`LB`, `A`, ...), from the keys in use now
/// ([`crate::keybinds`]), so a key changed in the menu shows in the next frame's prompts.
pub(crate) fn cap(control: &str) -> Option<String> {
    crate::keybinds::prompt_cap(control, MOUSE.load(Ordering::Relaxed))
}

/// A title texture's first detiled level, `pitch` bytes a row: what the
/// title sees of it may be changed here.
pub(crate) fn detiled(format: DXGI_FORMAT, width: u32, height: u32, pitch: usize, linear: &mut [u8]) {
    #[cfg(feature = "diagnostics")]
    dump(format, width, height, pitch, linear);
    let _ = (format, width, height, pitch, linear);
}

/// `VICTORY_DUMP_DETILED=<folder>` (diagnostics builds): every texture's
/// first level as detiled, once per content, to the folder as
/// `<seconds since the first>-<hash>-<w>x<h>-f<format>-p<pitch>.bin`. Game
/// data: it stays outside the repository.
#[cfg(feature = "diagnostics")]
fn dump(format: DXGI_FORMAT, width: u32, height: u32, pitch: usize, linear: &[u8]) {
    use std::sync::{Mutex, OnceLock};
    use std::time::Instant;
    static DIR: OnceLock<Option<(std::path::PathBuf, Instant)>> = OnceLock::new();
    static SEEN: Mutex<Vec<u128>> = Mutex::new(Vec::new());
    let Some((dir, start)) = DIR.get_or_init(|| {
        let dir = std::path::PathBuf::from(std::env::var_os("VICTORY_DUMP_DETILED")?);
        std::fs::create_dir_all(&dir).ok()?;
        Some((dir, Instant::now()))
    }) else {
        return;
    };
    if linear.len() > 2 << 20 {
        return;
    }
    let hash = crate::texture::digest(linear).0;
    {
        let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
        if seen.contains(&hash) || seen.len() >= 20000 {
            return;
        }
        seen.push(hash);
    }
    let name = format!(
        "{:04}-{hash:032x}-{width}x{height}-f{}-p{pitch}.bin",
        start.elapsed().as_secs(),
        format.0
    );
    let _ = std::fs::write(dir.join(name), linear);
}
