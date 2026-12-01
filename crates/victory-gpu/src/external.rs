//! Host work recorded into a title's command list in place of a console
//! library's (NVIDIA DLSS in place of the title's FidelityFX upscaler, see
//! `victory_hle::modules::fidelityfx`): the host device, and a way to record
//! at the place in the title's list where the library was called.
//!
//! With `VICTORY_THIN=1` the title's list calls are only written down and
//! translated later by threads of ours (`crate::list::thin`): the work is
//! written down too, as a closure, and runs there in its turn, on the list
//! of ours the recording goes to. Without it the work runs at once on the
//! title list's host list. Either way it sees the host list as the title's
//! commands before it left it, and what it binds (heaps, root signatures,
//! pipeline) is set again before the list's next draw or dispatch.

use windows::Win32::Graphics::Direct3D12::{ID3D12Device, ID3D12GraphicsCommandList, ID3D12Resource};

use crate::host::HostList;
use crate::object::This;

/// What host work gets: the host list, and title textures' host copies in
/// the states it needs.
pub struct Work<'a> {
    list: &'a HostList,
}

/// A host texture, as [`Work::texture`] gives it.
pub type Texture = ID3D12Resource;

/// Host work for a title list: runs once, on the thread that records it.
pub type Job = Box<dyn FnOnce(&Work) + Send>;

/// Host resource states (`D3D12_RESOURCE_STATES`).
pub const NON_PIXEL_SHADER_RESOURCE: u32 = 0x40;
pub const UNORDERED_ACCESS: u32 = 0x8;

impl<'a> Work<'a> {
    pub(crate) fn new(list: &'a HostList) -> Self {
        Work { list }
    }

    /// The host list, open for recording.
    pub fn list(&self) -> &ID3D12GraphicsCommandList {
        &self.list.list
    }

    /// The host copy of title texture `resource` (its address), brought up
    /// to date as a compute shader's view of it would be (title memory, an
    /// alias, a depth texture's colour twin), then moved to `state`. `None`
    /// for a buffer, or if the host copy cannot take that state.
    pub fn texture(&self, resource: usize, state: u32) -> Option<ID3D12Resource> {
        let resource = resource as This;
        let texture = crate::resource::host_resource(resource)?.clone();
        let aliased = crate::resource::alias_of(resource)
            .is_some_and(|source| crate::texture::alias(self.list, resource, source));
        if !aliased && crate::texture::title_written(&texture) {
            crate::texture::upload_from(self.list, resource, 0);
        }
        self.list.twin_use(resource, false, state == UNORDERED_ACCESS);
        if crate::host::legal_state(&texture, state) != state {
            return None;
        }
        crate::list::ensure_state(self.list, resource, state);
        self.list.keep(&texture);
        Some(texture)
    }

    /// Moves title texture `resource` to host state `state` (back where the
    /// title's next commands expect it).
    pub fn put(&self, resource: usize, state: u32) {
        crate::list::ensure_state(self.list, resource as This, state);
    }

    /// The work wrote title texture `resource` on the card: its contents are
    /// the host copy's, not title memory's.
    pub fn written(&self, resource: usize) {
        crate::texture::host_written(resource as This);
    }
}

/// The host D3D12 device, made on first use; `None` without a host GPU.
pub fn host_device() -> Option<ID3D12Device> {
    crate::host::host().map(|h| h.device.clone())
}

/// Records `job` into title list `list` (its address) where the title's
/// commands stand now; false if it has none to record into.
pub fn record(list: usize, job: Job) -> bool {
    crate::list::external(
        list as This,
        Box::new(move |host| {
            job(&Work::new(host));
            true
        }),
    )
}

/// A title texture's host copy, moved to the host resource `state` in
/// `list`, and the state it is in: `state` without the bits the host copy
/// cannot take (see `host::legal_state`). What the list records next finds
/// it there and must leave it there. The list holds the texture until it is
/// reset. `None` for a buffer.
pub(crate) fn host_texture(list: &HostList, resource: This, state: u32) -> Option<(ID3D12Resource, u32)> {
    let texture = crate::resource::host_resource(resource)?.clone();
    crate::list::ensure_state(list, resource, state);
    let state = crate::host::legal_state(&texture, state);
    Some((texture, state))
}

/// Prepares a title-authored input with the alias, upload and depth twin
/// rules a compute shader's resource view has in the renderer.
pub(crate) fn prepare_input(list: &HostList, resource: This) -> Option<()> {
    let texture = crate::resource::host_resource(resource)?;
    let aliased = crate::resource::alias_of(resource).is_some_and(|source| crate::texture::alias(list, resource, source));
    if !aliased && crate::texture::title_written(texture) {
        crate::texture::upload_from(list, resource, 0);
    }
    list.twin_use(resource, false, false);
    Some(())
}

/// The library wrote `resource` on the host: its contents are there, not in
/// title memory.
pub(crate) fn output_written(resource: This) {
    crate::texture::host_written(resource);
}

/// Sends what the title submitted (the line of submissions first) and
/// settles it, before a library lets go of resources the GPU may still use.
pub fn finish_submitted() {
    crate::queue::before_sync();
    crate::host::settle_for_fence();
}
