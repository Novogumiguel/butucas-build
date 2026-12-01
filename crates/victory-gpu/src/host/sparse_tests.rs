use super::{read_pieces, read_sparse};
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_NOACCESS, PAGE_READWRITE, VirtualAlloc,
    VirtualFree, VirtualProtect,
};

/// A committed block of `pages` 4 KiB pages holding a nonzero pattern,
/// with the pages in `holes` made inaccessible.
fn block(pages: usize, holes: &[usize]) -> *mut u8 {
    // SAFETY: a fresh private allocation, written inside its bounds.
    unsafe {
        let p = VirtualAlloc(std::ptr::null(), pages * 4096, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE)
            as *mut u8;
        assert!(!p.is_null());
        for i in 0..pages * 4096 {
            p.add(i).write((i % 251) as u8 | 1);
        }
        for &h in holes {
            let mut old = 0;
            assert_ne!(VirtualProtect(p.add(h * 4096).cast(), 4096, PAGE_NOACCESS, &mut old), 0);
        }
        p
    }
}

#[test]
fn pieces_match_the_query_loop_over_holes() {
    let pages = 64; // 256 KiB: four 64 KiB pieces
    // a lone page, a run across a piece edge, and the last page
    let holes = [3usize, 15, 16, 40, 63];
    let src = block(pages, &holes);
    let len = pages * 4096;
    let mut old = vec![0xCCu8; len];
    let mut new = vec![0xCCu8; len];
    read_sparse(src, old.as_mut_ptr(), len);
    read_pieces(src, new.as_mut_ptr(), len);
    assert_eq!(old, new);
    for p in 0..pages {
        let page = &new[p * 4096..(p + 1) * 4096];
        if holes.contains(&p) {
            assert!(page.iter().all(|&b| b == 0), "hole {p} not zero");
        } else {
            assert!(page.iter().all(|&b| b != 0), "page {p} not read");
        }
    }
    // SAFETY: frees the allocation made above.
    unsafe { VirtualFree(src.cast(), 0, MEM_RELEASE) };
}

#[test]
fn bounded_pieces_match_over_a_big_hole_and_a_short_tail() {
    // 40 pages: pages 0-1 read, 2..=33 a hole (two dead pieces and more),
    // 34..=39 read again (a 24 KiB tail shorter than a piece).
    let pages = 40;
    let holes: Vec<usize> = (2..34).collect();
    let src = block(pages, &holes);
    let len = pages * 4096;
    let mut old = vec![0xCCu8; len];
    let mut new = vec![0xCCu8; len];
    read_sparse(src, old.as_mut_ptr(), len);
    super::read_pieces_bounded(src, new.as_mut_ptr(), len);
    assert_eq!(old, new);
    assert!(new[2 * 4096..34 * 4096].iter().all(|&b| b == 0));
    assert!(new[34 * 4096..].iter().all(|&b| b != 0));
    // SAFETY: frees the allocation made above.
    unsafe { VirtualFree(src.cast(), 0, MEM_RELEASE) };
}

#[test]
fn pieces_match_the_query_loop_without_holes() {
    let src = block(32, &[]);
    let len = 32 * 4096;
    let mut old = vec![0u8; len];
    let mut new = vec![0u8; len];
    read_sparse(src, old.as_mut_ptr(), len);
    read_pieces(src, new.as_mut_ptr(), len);
    assert_eq!(old, new);
    // SAFETY: frees the allocation made above.
    unsafe { VirtualFree(src.cast(), 0, MEM_RELEASE) };
}
