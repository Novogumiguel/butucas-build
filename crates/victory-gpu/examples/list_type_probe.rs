//! Which list types run on which host queue (a probe for `VICTORY_ASYNC_COMPUTE`).
//!
//! Makes a copy list of each type (direct, compute), runs it on a direct queue
//! and on a compute queue, and says whether the bytes arrived and whether the
//! device survived. Run it with no arguments; it needs an NVIDIA adapter.
//! Nothing of the title in it: a buffer of counting bytes.

use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};
use windows::core::Interface;

const SIZE: u64 = 4096;

unsafe fn buffer(device: &ID3D12Device, heap: D3D12_HEAP_TYPE, state: D3D12_RESOURCE_STATES) -> windows::core::Result<ID3D12Resource> {
    let props = D3D12_HEAP_PROPERTIES { Type: heap, ..Default::default() };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: SIZE,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ..Default::default()
    };
    let mut out: Option<ID3D12Resource> = None;
    // SAFETY: plain creation, `out` receives the resource.
    unsafe { device.CreateCommittedResource(&props, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut out)? };
    Ok(out.unwrap())
}

fn main() -> windows::core::Result<()> {
    // SAFETY: a probe: plain D3D12 calls on objects made here.
    unsafe {
        let factory: IDXGIFactory4 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))?;
        let mut device: Option<ID3D12Device> = None;
        for i in 0.. {
            let Ok(adapter) = factory.EnumAdapters1(i) else { break };
            let desc = adapter.GetDesc1()?;
            if String::from_utf16_lossy(&desc.Description).contains("NVIDIA") {
                D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device)?;
                break;
            }
        }
        let device = device.expect("an NVIDIA adapter");
        let event = CreateEventW(None, false, false, None)?;
        let kinds = [("direct", D3D12_COMMAND_LIST_TYPE_DIRECT), ("compute", D3D12_COMMAND_LIST_TYPE_COMPUTE)];
        // One pair per run (a wrong pair may remove the device): `list_type_probe <queue> <list>`.
        let args: Vec<String> = std::env::args().collect();
        let want = |name: &str, i: usize| args.get(i).is_none_or(|a| a == name);
        for (qname, qkind) in kinds.into_iter().filter(|k| want(k.0, 1)) {
            let queue: ID3D12CommandQueue =
                device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: qkind, ..Default::default() })?;
            for (lname, lkind) in kinds.into_iter().filter(|k| want(k.0, 2)) {
                let up = buffer(&device, D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ)?;
                let down = buffer(&device, D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST)?;
                let mid = buffer(&device, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_STATE_COMMON)?;
                let mut at = std::ptr::null_mut();
                up.Map(0, None, Some(&mut at))?;
                for i in 0..SIZE as usize {
                    *at.cast::<u8>().add(i) = (i % 251) as u8 + 1;
                }
                up.Unmap(0, None);
                let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(lkind)?;
                let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, lkind, &allocator, None)?;
                list.CopyBufferRegion(&mid, 0, &up, 0, SIZE);
                let to = |before, after| D3D12_RESOURCE_BARRIER {
                    Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
                    Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
                    Anonymous: D3D12_RESOURCE_BARRIER_0 {
                        Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                            pResource: std::mem::ManuallyDrop::new(Some(mid.clone())),
                            Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                            StateBefore: before,
                            StateAfter: after,
                        }),
                    },
                };
                list.ResourceBarrier(&[to(D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
                list.CopyBufferRegion(&down, 0, &mid, 0, SIZE);
                println!("recorded {lname} list");
                list.Close()?;
                let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?;
                queue.ExecuteCommandLists(&[Some(list.cast::<ID3D12CommandList>()?)]);
                queue.Signal(&fence, 1)?;
                println!("sent on {qname} queue; removed: {:?}", device.GetDeviceRemovedReason());
                fence.SetEventOnCompletion(1, event)?;
                WaitForSingleObject(event, INFINITE);
                let mut at = std::ptr::null_mut();
                down.Map(0, None, Some(&mut at))?;
                let ok = (0..SIZE as usize).all(|i| *at.cast::<u8>().add(i) == (i % 251) as u8 + 1);
                down.Unmap(0, None);
                println!(
                    "{lname} list on a {qname} queue: bytes {} (device removed: {:?})",
                    if ok { "arrived" } else { "did not arrive" },
                    device.GetDeviceRemovedReason()
                );
                if device.GetDeviceRemovedReason().is_err() {
                    return Ok(());
                }
            }
        }
    }
    Ok(())
}
