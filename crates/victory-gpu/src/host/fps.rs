//! The frame-rate line without its box (`VICTORY_FPS_LINE=2`): letters half seen through, in the top
//! right corner, drawn over the picture with blending. `menu.rs` says what it reads; the box in the
//! left corner (`=1`) is that module's copy. One draw of a rectangle, its text in root constants.

use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP, ID3DBlob};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Foundation::RECT;
use windows::core::{PCSTR, s};

use super::font::glyph;
use super::{Host, HostList, transition};

/// The letters that fit: two constants each, after the eight of the rectangle, in the 64 a root signature holds.
pub(super) const LETTERS: usize = 28;
/// Dots around the text, and a letter's cell (5 by 7 dots and a gap).
const RIM: u32 = 3;
const CELL: u32 = 6;
const ROWS: u32 = 7;

const SOURCE: &str = r#"
cbuffer Line : register(b0) { float4 rect; uint letters; float dot_; float white; uint unused; uint4 text[14]; };
[RootSignature("RootConstants(b0, num32BitConstants=64)")]
float4 vs(uint id : SV_VertexID, out float2 at : AT) : SV_Position {
    float2 c = float2(id & 1, id >> 1);
    at = c * float2(letters * 6 + 5, 13);
    return float4(lerp(rect.xy, rect.zw, c), 0, 1);
}
bool lit(int2 p) {
    if (p.x < 0 || p.y < 0 || p.y >= 7 || p.x >= int(letters * 6) || p.x % 6 == 5) return false;
    uint i = uint(p.x) / 6, n = p.y * 5 + (4 - uint(p.x) % 6);
    uint2 bits = (i & 1) ? text[i >> 1].zw : text[i >> 1].xy;
    return n < 30 ? (bits.x >> n) & 1 : (bits.y >> (n - 30)) & 1;
}
float4 ps(float4 pos : SV_Position, float2 at : AT) : SV_Target {
    int2 p = int2(floor(at)) - 3;
    if (lit(p)) return float4(white.xxx, 0.8);
    bool near = false;
    [unroll] for (int y = -1; y <= 1; y++) [unroll] for (int x = -1; x <= 1; x++) near = near || lit(p + int2(x, y));
    return float4(0, 0, 0, near ? 0.5 : 0.15);
}
"#;

/// What draws it, made at the first frame that shows it.
pub(super) struct FpsLine {
    root: ID3D12RootSignature,
    pso: ID3D12PipelineState,
    format: DXGI_FORMAT,
}
// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for FpsLine {}

fn compile(entry: PCSTR, target: PCSTR) -> windows::core::Result<ID3DBlob> {
    let mut code: Option<ID3DBlob> = None;
    // SAFETY: the source and names live through the call; the out pointer is ours.
    unsafe {
        D3DCompile(SOURCE.as_ptr().cast(), SOURCE.len(), s!("fps"), None, None, entry, target, 0, 0, &mut code, None)?;
    }
    code.ok_or_else(windows::core::Error::empty)
}

/// A letter's 35 dots: six rows of five in the first word, the last row in the second.
fn bits(c: u8) -> [u32; 2] {
    let rows = glyph(c.to_ascii_uppercase());
    let first = rows[..6].iter().enumerate().fold(0, |b, (y, &row)| b | u32::from(row) << (y * 5));
    [first, u32::from(rows[6])]
}

impl FpsLine {
    pub(super) fn new(host: &Host, format: DXGI_FORMAT) -> windows::core::Result<FpsLine> {
        let (vs, ps) = (compile(s!("vs"), s!("vs_5_1"))?, compile(s!("ps"), s!("ps_5_1"))?);
        // SAFETY: the blobs' own bytes, alive through the calls.
        unsafe {
            let code = |b: &ID3DBlob| D3D12_SHADER_BYTECODE { pShaderBytecode: b.GetBufferPointer(), BytecodeLength: b.GetBufferSize() };
            let root: ID3D12RootSignature =
                host.device.CreateRootSignature(0, std::slice::from_raw_parts(vs.GetBufferPointer().cast::<u8>(), vs.GetBufferSize()))?;
            let mut desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root),
                VS: code(&vs),
                PS: code(&ps),
                SampleMask: u32::MAX,
                RasterizerState: D3D12_RASTERIZER_DESC { FillMode: D3D12_FILL_MODE_SOLID, CullMode: D3D12_CULL_MODE_NONE, ..Default::default() },
                PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
                NumRenderTargets: 1,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                ..Default::default()
            };
            desc.RTVFormats[0] = format;
            desc.BlendState.RenderTarget[0] = D3D12_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: D3D12_BLEND_SRC_ALPHA,
                DestBlend: D3D12_BLEND_INV_SRC_ALPHA,
                BlendOp: D3D12_BLEND_OP_ADD,
                SrcBlendAlpha: D3D12_BLEND_ZERO,
                DestBlendAlpha: D3D12_BLEND_ONE,
                BlendOpAlpha: D3D12_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8,
                ..Default::default()
            };
            let pso = host.device.CreateGraphicsPipelineState(&desc)?;
            Ok(FpsLine { root, pso, format })
        }
    }

    /// Whether this was made for pictures of `format`.
    pub(super) fn fits(&self, format: DXGI_FORMAT) -> bool {
        self.format == format
    }

    /// Records `text` over `back`, which is in the copy-destination state before and after.
    pub(super) fn draw(&self, host: &Host, list: &HostList, back: &ID3D12Resource, (width, height): (u32, u32), text: &str) {
        let letters = text.len().min(LETTERS);
        let dot = (height / 540).max(1);
        let size = [(letters as u32 * CELL + 2 * RIM - 1) * dot, (ROWS + 2 * RIM) * dot];
        let (right, top) = (width.saturating_sub(8 * dot), 8 * dot);
        let left = right.saturating_sub(size[0]);
        let clip = |x: u32, of: u32| x as f32 / of as f32 * 2.0 - 1.0;
        let white: f32 = if self.format == DXGI_FORMAT_R10G10B10A2_UNORM && crate::hdr::active() { 0.58 } else { 1.0 };
        let mut constants = [0u32; 64];
        constants[..4].copy_from_slice(&[clip(left, width), -clip(top, height), clip(right, width), -clip(top + size[1], height)].map(f32::to_bits));
        constants[4..7].copy_from_slice(&[letters as u32, (dot as f32).to_bits(), white.to_bits()]);
        for (i, c) in text.bytes().take(letters).enumerate() {
            constants[8 + 2 * i..10 + 2 * i].copy_from_slice(&bits(c));
        }
        let list = &list.list;
        // SAFETY: an open list and live objects; as many constants as the root signature declares.
        unsafe {
            list.ResourceBarrier(&[transition(back, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_RENDER_TARGET)]);
            let rtv = host.rtv(Some(back), None);
            list.OMSetRenderTargets(1, Some(&rtv), false, None);
            list.SetGraphicsRootSignature(&self.root);
            list.SetPipelineState(&self.pso);
            list.SetGraphicsRoot32BitConstants(0, 64, constants.as_ptr().cast(), 0);
            list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            list.RSSetViewports(&[D3D12_VIEWPORT { Width: width as f32, Height: height as f32, MaxDepth: 1.0, ..Default::default() }]);
            list.RSSetScissorRects(&[RECT { right: width as i32, bottom: height as i32, ..Default::default() }]);
            list.DrawInstanced(4, 1, 0, 0);
            list.ResourceBarrier(&[transition(back, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_DEST)]);
        }
    }
}
