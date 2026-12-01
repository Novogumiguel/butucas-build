//! The title's graphics settings, seen and changed before it applies them
//! (`VICTORY_TITLE_SETTINGS`, off without it; `victory-gpu`'s `quality` says
//! what to write there).
//!
//! One function of the title applies the settings object (its first argument;
//! the second says whether it is the first time): each field, a level or a
//! number, goes to the global its part of the renderer reads. The object
//! itself is read later too, by many places. So the function is entered
//! through ours, which writes the fields asked for and calls it.
//!
//! Where the function is, the bytes it begins with and how many of them are
//! whole instructions that mean the same anywhere (`settings.at`,
//! `settings.bytes`, `settings.moved`) are facts of the title, in its
//! `title` folder ([`victory_core::title`]); without them nothing is done.

use victory_core::title;

/// Where the function is, the bytes it begins with and the length of the whole
/// instructions among them that are moved (14: a jump of ours fills them).
fn function() -> Option<(usize, Vec<u8>, usize)> {
    let moved = usize::try_from(title::number("settings.moved")?).ok()?;
    let bytes = title::bytes("settings.bytes")?;
    (moved == 14 && moved <= bytes.len()).then_some((usize::try_from(title::number("settings.at")?).ok()?, bytes, moved))
}

/// `jmp [rip]` and the address: 14 bytes.
fn jump(to: usize) -> [u8; 14] {
    let mut code = [0xff, 0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    code[6..].copy_from_slice(&(to as u64).to_le_bytes());
    code
}

/// Makes the title's settings function, in the image of `size` bytes at `base`, begin
/// at `ours`. The address to call for what it did before; `None` if its bytes
/// are not the ones expected (another build), nothing is known of them or Windows refused.
///
/// # Safety
/// The image stays mapped and no thread runs its code yet. `ours` is an
/// `extern "system" fn(*mut u8, u8)` for as long as the process lives.
#[cfg(windows)]
pub unsafe fn enter_through(base: usize, size: usize, ours: usize) -> Option<usize> {
    use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, PAGE_READWRITE, VirtualAlloc, VirtualProtect,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let (offset, expected, moved) = function()?;
    if offset + expected.len() > size {
        return None;
    }
    let at = (base + offset) as *mut u8;
    // SAFETY: inside the mapped image (checked above), and no thread runs it
    // yet; the block for the moved instructions is ours and is never freed.
    unsafe {
        if std::slice::from_raw_parts(at, expected.len()) != expected {
            return None;
        }
        let block = VirtualAlloc(std::ptr::null(), 4096, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE).cast::<u8>();
        if block.is_null() {
            return None;
        }
        std::ptr::copy_nonoverlapping(at, block, moved);
        std::ptr::copy_nonoverlapping(jump(at as usize + moved).as_ptr(), block.add(moved), 14);
        let mut old = 0;
        if VirtualProtect(block.cast(), 4096, PAGE_EXECUTE_READ, &mut old) == 0
            || VirtualProtect(at.cast(), moved, PAGE_EXECUTE_READWRITE, &mut old) == 0
        {
            return None;
        }
        std::ptr::copy_nonoverlapping(jump(ours).as_ptr(), at, moved);
        VirtualProtect(at.cast(), moved, old, &mut old);
        FlushInstructionCache(GetCurrentProcess(), at.cast(), moved);
        FlushInstructionCache(GetCurrentProcess(), block.cast(), moved + 14);
        Some(block as usize)
    }
}
