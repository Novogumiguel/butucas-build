//! Minimal COM `IUnknown` attachment that returns a pooled [`Piece`] when
//! the last D3D12 reference to its placed resource drops.

use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering};

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;
use windows::core::{GUID, HRESULT, IUnknown, Interface};

use super::allocator::Piece;

/// Which host pool a placed resource returns its piece to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Kind {
    Texture,
    /// A buffer the CPU maps (`copy_buffer`).
    Mapped,
    /// A buffer in the card's own memory (`card_buffer`).
    Card,
    /// A buffer in card memory the CPU maps (`bar_buffer`).
    Bar,
}

#[repr(C)]
struct Reclaim {
    methods: &'static [*const (); 3],
    references: AtomicU32,
    piece: Piece,
    /// The resource's raw interface address (its key in `PLACED` for textures).
    resource: usize,
    kind: Kind,
}

struct Methods([*const (); 3]);
// SAFETY: function addresses only.
unsafe impl Sync for Methods {}

static RECLAIM: Methods = Methods([query as *const (), add_ref as *const (), release as *const ()]);

unsafe extern "system" fn query(this: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    const E_NOINTERFACE: HRESULT = HRESULT(0x8000_4002_u32 as i32);
    // SAFETY: COM's arguments.
    unsafe {
        if out.is_null() {
            return HRESULT(0x8000_4003_u32 as i32);
        }
        if iid.as_ref().is_some_and(|iid| *iid == IUnknown::IID) {
            add_ref(this);
            *out = this;
            return HRESULT(0);
        }
        *out = std::ptr::null_mut();
    }
    E_NOINTERFACE
}

unsafe extern "system" fn add_ref(this: *mut c_void) -> u32 {
    // SAFETY: one of ours, alive while a reference to it is.
    unsafe { (*this.cast::<Reclaim>()).references.fetch_add(1, Ordering::Relaxed) + 1 }
}

unsafe extern "system" fn release(this: *mut c_void) -> u32 {
    // SAFETY: as above; the last reference frees the box it was made as.
    unsafe {
        let left = (*this.cast::<Reclaim>()).references.fetch_sub(1, Ordering::AcqRel) - 1;
        if left == 0 {
            let gone = Box::from_raw(this.cast::<Reclaim>());
            super::release_piece(gone.piece, gone.resource, gone.kind);
        }
        left
    }
}

/// Attaches a reclaim hook to `resource` so `piece` returns to the pool of
/// `kind` when the last reference to `resource` goes. Returns `false` if the
/// driver rejected the private data (then the piece stays leaked rather than
/// risking reuse under a live resource).
pub(super) fn attach(resource: &ID3D12Resource, piece: Piece, kind: Kind) -> bool {
    const KEY: GUID = GUID::from_u128(0x6f0e2f0c_5a59_4b1e_9a3f_7f4d2c9be713);
    let at = resource.as_raw() as usize;
    let made = Box::into_raw(Box::new(Reclaim {
        methods: &RECLAIM.0,
        references: AtomicU32::new(1),
        piece,
        resource: at,
        kind,
    }));
    // SAFETY: a COM object of ours with one reference, which this takes and
    // drops at the end; the resource takes its own.
    unsafe {
        let object = IUnknown::from_raw(made.cast());
        if resource.SetPrivateDataInterface(&KEY, &object).is_err() {
            std::mem::forget(object);
            return false;
        }
    }
    true
}
