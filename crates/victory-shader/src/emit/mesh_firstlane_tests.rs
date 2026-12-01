//! A mesh READFIRSTLANE must use the console's 64 lanes, independently of the
//! host wave width. Synthetic instructions only; no title data or compiler assets.
//! Run this hardware test alone, with --test-threads=1. Debug support is required.

use super::*;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::core::Interface;

const THREADS: usize = 128;
const GUARD_WORDS: usize = 4;
const RECORD_WORDS: usize = 4;
const WORDS: usize = THREADS * RECORD_WORDS + 2 * GUARD_WORDS;
const SENTINEL: u32 = 0xa5c3_7e19;
const WRITTEN: u32 = 0x1357_9bdf;

fn shader() -> HostShader {
    shader_with_mask(false)
}

fn shader_with_mask(masked: bool) -> HostShader {
    // Mesh user-data dword 0 starts at physical s8, after the system SGPRs.
    let mut words = vec![s_mov_b32(9, 0x80)];
    words.extend_from_slice(&s_load_dwordx4(12, 8));
    words.push(0xbf8c_0000); // s_waitcnt 0: the UAV descriptor is ready.
    words.extend_from_slice(&vop3(0x365, 0, 0xc1, 0x80, 0)); // mbcnt_lo(-1, 0)
    words.extend_from_slice(&vop3(0x366, 0, 0xc1, vgpr(0), 0)); // mbcnt_hi(-1, lo)
    words.extend_from_slice(&[0x9382_ff03, 0x0004_0018]); // s2 = s3 wave index, bits24..27
    words.extend_from_slice(&vop3(0x346, 0, sgpr(2), 0x86, vgpr(0))); // v0 = wave*64 + lane
    if masked {
        words.push(s_mov_b32(4, 0x80));
        words.push(0x7d88_0081); // v_cmp_gt_u32 vcc, 1, v0
        words.push(0xbe92_246a); // s_and_saveexec_b64 s[18:19], vcc
    }
    words.push(vop1(0x002, 4, vgpr(0))); // v_readfirstlane_b32 s4, v0
    if masked {
        words.push(0xbefe_0412); // s_mov_b64 exec, s[18:19]
    }
    words.push(vop1(0x001, 1, sgpr(4))); // v1 = the broadcast
    words.push(vop2(0x1a, 2, 0x84, 0)); // v2 = flat thread ID * 16
    words.extend_from_slice(&[vop2(0x1b, 3, 0xff, 0), 0xffff_ffc0]); // v3 = flat & !63
    words.extend_from_slice(&[vop1(0x001, 6, 0xff), WRITTEN]);
    for (index, data) in [0u32, 1, 3, 6].into_iter().enumerate() {
        words.extend_from_slice(&[
            0xe070_1000 | ((GUARD_WORDS + index) * 4) as u32,
            0x8003_0002 | data << 8, // offen v2, descriptor s[12:15]
        ]);
    }
    // Define every promised output. All primitives are degenerate and every
    // position is (0,0,0,1), so this does not exercise uninitialized mesh outputs.
    words.push(vop1(0x001, 4, 0x80));
    words.push(vop1(0x001, 6, 0xf2));
    words.extend_from_slice(&[0xf800_0941, 4]); // exp prim: indices (0,0,0)
    words.extend_from_slice(&[0xf800_08cf, 0x0604_0404]); // exp pos0: v4,v4,v4,v6
    words.push(S_ENDPGM);
    let native = NativeProgram {
        stage: HwStage::Ms,
        wave64: true,
        vgprs: 7,
        layout: vec![RootParam {
            root: RootType::Table,
            table_offset_dwords: 0,
            sgprs: 1,
            base_register: 0,
            user_data: 0,
            slot: 0,
        }],
        used: vec![UsedResource {
            kind: ResourceType::Uav,
            root: RootType::Table,
            table_offset_dwords: 0,
            lower_bound: 0,
            stride: 0,
            dwords: 4,
            user_data: 0,
            slot: 0,
        }],
        io: StageIo::Ms(crate::native::MeshIo {
            outputs: Vec::new(),
            clip_cntl: 0,
            threads: THREADS as u32,
            max_vertices: THREADS as u32,
            max_primitives: THREADS as u32,
            topology: 2,
            lds_bytes: 0,
        }),
        code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
    };
    let position = super::super::container::SigElement {
        name: "SV_Position".into(),
        index: 0,
        kind: 3,
        comp: 9,
        interp: 0,
        row: Some(0),
        col: 0,
        cols: 4,
        usage: 0xf,
        half: false,
        norm: 0,
    };
    let output = super::super::container::signature(&[position], false);
    let bytes = crate::dxbc::build(&[(crate::FourCC::OSG1, &output)]);
    let container = crate::Container::parse(&bytes).expect("synthetic mesh container");
    let p = ir::build(&native.code, native.wave64, native.vgprs).expect("mesh IR");
    let st = structure::structure(&p).expect("mesh structure");
    let res = resource::track(&p, &native.layout, native.stage, Some(&st)).expect("mesh resources");
    let io = io::raise(&p, &native).expect("mesh I/O");
    let mut shader = super::super::emit(&container, &native, &p, &st, &io, &res)
        .expect("production mesh translation");
    let mut validator = validator::Validator::load(validator::Validator::default_path().as_deref())
        .expect("dxil.dll is required");
    validator
        .validate(&mut shader.dxil)
        .expect("mesh DXIL validation");
    shader
}

fn shared_bytes(shader: &HostShader) -> u32 {
    let container = crate::Container::parse(&shader.dxil).expect("mesh container");
    let psv = container.part(crate::FourCC::PSV0).expect("mesh PSV0");
    u32::from_le_bytes(psv.data[4..8].try_into().unwrap())
}

#[test]
fn mesh_firstlane_partial_exec_keeps_existing_translation() {
    let before = lower::with_test_mesh_firstlane(false, || shader_with_mask(true));
    let after = lower::with_test_mesh_firstlane(true, || shader_with_mask(true));
    assert_eq!(after.dxil, before.dxil, "partial EXEC must not gain a group barrier");
    assert_eq!(shared_bytes(&after), 0, "no exchange scratch for an excluded read");
}

fn transition(
    resource: &ID3D12Resource,
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) -> D3D12_RESOURCE_BARRIER {
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                // SAFETY: a borrowed pointer; the barrier never releases it and
                // the caller retains the resource until the submission completes.
                pResource: unsafe { std::mem::transmute_copy(resource) },
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: before,
                StateAfter: after,
            }),
        },
    }
}

fn run(host: &Host, shader: &HostShader) -> Result<Vec<u32>, String> {
    let dev = &host.device;
    let error = |e: windows::core::Error| e.to_string();
    let root = host.root_signature_for(&[(shader, D3D12_SHADER_VISIBILITY_MESH)])?;
    #[repr(C, align(8))]
    struct Sub<T>(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE, T);
    #[repr(C)]
    struct Stream {
        root: Sub<*mut std::ffi::c_void>,
        mesh: Sub<D3D12_SHADER_BYTECODE>,
        raster: Sub<D3D12_RASTERIZER_DESC>,
        depth: Sub<D3D12_DEPTH_STENCIL_DESC>,
        targets: Sub<D3D12_RT_FORMAT_ARRAY>,
        samples: Sub<DXGI_SAMPLE_DESC>,
    }
    let mut stream = Stream {
        root: Sub(
            D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_ROOT_SIGNATURE,
            root.as_raw(),
        ),
        mesh: Sub(
            D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_MS,
            D3D12_SHADER_BYTECODE {
                pShaderBytecode: shader.dxil.as_ptr().cast(),
                BytecodeLength: shader.dxil.len(),
            },
        ),
        raster: Sub(
            D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_RASTERIZER,
            D3D12_RASTERIZER_DESC {
                FillMode: D3D12_FILL_MODE_SOLID,
                CullMode: D3D12_CULL_MODE_NONE,
                DepthClipEnable: true.into(),
                ..Default::default()
            },
        ),
        depth: Sub(
            D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_DEPTH_STENCIL,
            D3D12_DEPTH_STENCIL_DESC::default(),
        ),
        targets: Sub(
            D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_RENDER_TARGET_FORMATS,
            D3D12_RT_FORMAT_ARRAY::default(),
        ),
        samples: Sub(
            D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_SAMPLE_DESC,
            DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
        ),
    };
    let description = D3D12_PIPELINE_STATE_STREAM_DESC {
        SizeInBytes: size_of::<Stream>(),
        pPipelineStateSubobjectStream: (&raw mut stream).cast(),
    };
    let dev2: ID3D12Device2 = dev.cast().map_err(error)?;
    let bytes = (WORDS * 4) as u64;
    let buffer = |flags| D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: bytes,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: flags,
        ..Default::default()
    };
    // SAFETY: descriptions and data outlive the calls. Every GPU resource,
    // descriptor heap and command object is retained until this queue's fence.
    unsafe {
        let pso: ID3D12PipelineState = dev2.CreatePipelineState(&description).map_err(error)?;
        let queue: ID3D12CommandQueue = dev
            .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                ..Default::default()
            })
            .map_err(error)?;
        let allocator: ID3D12CommandAllocator = dev
            .CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)
            .map_err(error)?;
        let list: ID3D12GraphicsCommandList6 = dev
            .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, &pso)
            .map_err(error)?;
        let make = |heap, flags, state| -> Result<ID3D12Resource, String> {
            let mut resource = None;
            dev.CreateCommittedResource(
                &D3D12_HEAP_PROPERTIES {
                    Type: heap,
                    ..Default::default()
                },
                D3D12_HEAP_FLAG_NONE,
                &buffer(flags),
                state,
                None,
                &mut resource,
            )
            .map_err(error)?;
            resource.ok_or_else(|| "no resource".to_owned())
        };
        let upload = make(
            D3D12_HEAP_TYPE_UPLOAD,
            D3D12_RESOURCE_FLAG_NONE,
            D3D12_RESOURCE_STATE_GENERIC_READ,
        )?;
        let output = make(
            D3D12_HEAP_TYPE_DEFAULT,
            D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            D3D12_RESOURCE_STATE_COMMON,
        )?;
        let readback = make(
            D3D12_HEAP_TYPE_READBACK,
            D3D12_RESOURCE_FLAG_NONE,
            D3D12_RESOURCE_STATE_COPY_DEST,
        )?;
        let initial = [SENTINEL; WORDS];
        let mut mapped = std::ptr::null_mut();
        upload
            .Map(
                0,
                Some(&D3D12_RANGE { Begin: 0, End: 0 }),
                Some(&mut mapped),
            )
            .map_err(error)?;
        std::ptr::copy_nonoverlapping(initial.as_ptr(), mapped.cast::<u32>(), WORDS);
        upload.Unmap(0, None);
        let heap = |ty| -> Result<ID3D12DescriptorHeap, String> {
            dev.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: ty,
                NumDescriptors: 1,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                ..Default::default()
            })
            .map_err(error)
        };
        let views = heap(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV)?;
        let samplers = heap(D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER)?;
        dev.CreateUnorderedAccessView(
            &output,
            None,
            Some(&D3D12_UNORDERED_ACCESS_VIEW_DESC {
                Format: DXGI_FORMAT_R32_TYPELESS,
                ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
                Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                    Buffer: D3D12_BUFFER_UAV {
                        NumElements: WORDS as u32,
                        Flags: D3D12_BUFFER_UAV_FLAG_RAW,
                        ..Default::default()
                    },
                },
            }),
            views.GetCPUDescriptorHandleForHeapStart(),
        );
        list.CopyBufferRegion(&output, 0, &upload, 0, bytes);
        list.ResourceBarrier(&[transition(
            &output,
            D3D12_RESOURCE_STATE_COPY_DEST,
            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
        )]);
        list.SetDescriptorHeaps(&[Some(views.clone()), Some(samplers.clone())]);
        list.SetGraphicsRootSignature(&root);
        let user_data = vec![0u32; shader.user_data_dwords().max(1) as usize];
        list.SetGraphicsRoot32BitConstants(0, user_data.len() as u32, user_data.as_ptr().cast(), 0);
        list.RSSetViewports(&[D3D12_VIEWPORT {
            Width: 1.0,
            Height: 1.0,
            MaxDepth: 1.0,
            ..Default::default()
        }]);
        list.RSSetScissorRects(&[RECT {
            left: 0,
            top: 0,
            right: 1,
            bottom: 1,
        }]);
        list.DispatchMesh(1, 1, 1);
        list.ResourceBarrier(&[transition(
            &output,
            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            D3D12_RESOURCE_STATE_COPY_SOURCE,
        )]);
        list.CopyBufferRegion(&readback, 0, &output, 0, bytes);
        list.Close().map_err(error)?;
        queue.ExecuteCommandLists(&[Some(list.cast::<ID3D12CommandList>().map_err(error)?)]);
        let fence: ID3D12Fence = dev.CreateFence(0, D3D12_FENCE_FLAG_NONE).map_err(error)?;
        queue.Signal(&fence, 1).map_err(error)?;
        while fence.GetCompletedValue() < 1 {
            dev.GetDeviceRemovedReason().map_err(error)?;
            std::thread::yield_now();
        }
        dev.GetDeviceRemovedReason().map_err(error)?;
        readback
            .Map(
                0,
                Some(&D3D12_RANGE {
                    Begin: 0,
                    End: bytes as usize,
                }),
                Some(&mut mapped),
            )
            .map_err(error)?;
        let out = std::slice::from_raw_parts(mapped.cast::<u32>(), WORDS).to_vec();
        readback.Unmap(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }));
        Ok(out)
    }
}

fn debug_errors(info: &ID3D12InfoQueue) -> Vec<String> {
    let mut errors = Vec::new();
    // SAFETY: each message uses the requested size with u64 alignment. The
    // description pointer is consumed while its owning message buffer is alive.
    unsafe {
        assert_eq!(
            info.GetNumMessagesDiscardedByMessageCountLimit(),
            0,
            "no discarded D3D12 messages"
        );
        for index in 0..info.GetNumStoredMessages() {
            let mut size = 0;
            info.GetMessage(index, None, &mut size)
                .expect("debug message size");
            let mut storage = vec![0u64; size.div_ceil(8)];
            let message = storage.as_mut_ptr().cast::<D3D12_MESSAGE>();
            info.GetMessage(index, Some(message), &mut size)
                .expect("debug message");
            let message = &*message;
            if message.Severity.0 <= D3D12_MESSAGE_SEVERITY_WARNING.0 {
                let description = if message.DescriptionByteLength > 1 {
                    String::from_utf8_lossy(std::slice::from_raw_parts(
                        message.pDescription,
                        message.DescriptionByteLength - 1,
                    ))
                    .into_owned()
                } else {
                    String::new()
                };
                errors.push(format!(
                    "{} {:?}: {description}",
                    message.ID.0, message.Severity
                ));
            }
        }
    }
    errors
}

#[test]
#[ignore = "requires hardware mesh shaders and the debug layer; run alone by exact name"]
fn mesh_readfirstlane_uses_console_wave64_on_hardware() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    assert!(
        !std::env::var("VICTORY_WARP").is_ok_and(|v| v == "1"),
        "hardware is required"
    );
    let shader = shader();
    let on = std::env::var_os("VICTORY_MESH_FIRSTLANE").is_some_and(|v| v == "1");
    assert_eq!(shared_bytes(&shader), if on { THREADS as u32 * 4 } else { 0 },
        "PSV0 must include exactly the reserved exchange scratch");
    // SAFETY: the debug layer is enabled before the test creates its device.
    unsafe {
        let mut debug: Option<ID3D12Debug> = None;
        D3D12GetDebugInterface(&mut debug).expect("D3D12 debug layer is required");
        debug.expect("D3D12 debug interface").EnableDebugLayer();
    }
    let host = Host::new(false).expect("hardware SM6.6 device is required");
    let info: ID3D12InfoQueue = host
        .device
        .cast()
        .expect("D3D12 message collector is required");
    // SAFETY: adapter and feature queries write structures of the supplied sizes.
    unsafe {
        let factory: IDXGIFactory4 =
            CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).expect("DXGI");
        let adapter: IDXGIAdapter1 = factory
            .EnumAdapterByLuid(host.device.GetAdapterLuid())
            .expect("adapter");
        let desc = adapter.GetDesc1().expect("adapter description");
        assert_eq!(
            desc.Flags & 2,
            0,
            "software adapter is not a hardware control"
        );
        assert_ne!(
            (desc.VendorId, desc.DeviceId),
            (0x1414, 0x8c),
            "WARP is not the hardware control"
        );
        let mut mesh = D3D12_FEATURE_DATA_D3D12_OPTIONS7::default();
        host.device
            .CheckFeatureSupport(
                D3D12_FEATURE_D3D12_OPTIONS7,
                (&raw mut mesh).cast(),
                size_of_val(&mesh) as u32,
            )
            .expect("mesh feature query");
        assert_ne!(
            mesh.MeshShaderTier, D3D12_MESH_SHADER_TIER_NOT_SUPPORTED,
            "mesh support is required"
        );
        let mut wave = D3D12_FEATURE_DATA_D3D12_OPTIONS1::default();
        host.device
            .CheckFeatureSupport(
                D3D12_FEATURE_D3D12_OPTIONS1,
                (&raw mut wave).cast(),
                size_of_val(&wave) as u32,
            )
            .expect("wave feature query");
        eprintln!(
            "MS READFIRSTLANE hardware {:04x}:{:04x}, host wave range {}..{}, console64, 128 threads",
            desc.VendorId, desc.DeviceId, wave.WaveLaneCountMin, wave.WaveLaneCountMax
        );
    }
    let result = run(&host, &shader);
    let errors = debug_errors(&info);
    assert!(
        errors.is_empty(),
        "D3D12 errors/warnings: {errors:#?}; output: {result:?}"
    );
    let out = result.expect("mesh execution and readback");
    assert_eq!(out.len(), WORDS);
    assert_eq!(
        &out[..GUARD_WORDS],
        &[SENTINEL; GUARD_WORDS],
        "prefix guard"
    );
    assert_eq!(
        &out[WORDS - GUARD_WORDS..],
        &[SENTINEL; GUARD_WORDS],
        "suffix guard"
    );
    let mut observed = Vec::with_capacity(THREADS);
    for lane in 0..THREADS {
        let record = &out[GUARD_WORDS + lane * RECORD_WORDS..][..RECORD_WORDS];
        assert_eq!(record[0], lane as u32, "flat ID at slot {lane}");
        assert_eq!(
            record[2],
            (lane as u32) & !63,
            "independent wave-base control at lane {lane}"
        );
        assert_eq!(record[3], WRITTEN, "store marker at lane {lane}");
        observed.push(record[1]);
    }
    let expected: Vec<u32> = (0..THREADS).map(|lane| lane as u32 & !63).collect();
    eprintln!("MS READFIRSTLANE observed all128 = {observed:?}");
    assert_eq!(
        observed, expected,
        "mesh READFIRSTLANE must span each console wave of64"
    );
}
