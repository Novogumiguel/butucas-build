//! What a command had bound, in words a person debugging a picture needs:
//! the textures it could read or write (format, dimension, view swizzle,
//! layout) and the root constants. Used by `--pixel` (`--bound-slots`), after
//! each command that changed the texel. Read from the capture; no device.
//!
//! The capture holds the PC resource and the view as the host layer made
//! them. Whether the title's own data was BCPack-compressed is decided before
//! that (the loader decodes it), so it is not visible here: a block
//! compressed format says only that the card sees BC blocks.

use super::*;

/// The name of a DXGI format number (the ones a title uses; others by number).
pub(super) fn format_name(f: i32) -> String {
    const NAMES: [&str; 100] = [
        "UNKNOWN", "R32G32B32A32_TYPELESS", "R32G32B32A32_FLOAT", "R32G32B32A32_UINT", "R32G32B32A32_SINT",
        "R32G32B32_TYPELESS", "R32G32B32_FLOAT", "R32G32B32_UINT", "R32G32B32_SINT", "R16G16B16A16_TYPELESS",
        "R16G16B16A16_FLOAT", "R16G16B16A16_UNORM", "R16G16B16A16_UINT", "R16G16B16A16_SNORM", "R16G16B16A16_SINT",
        "R32G32_TYPELESS", "R32G32_FLOAT", "R32G32_UINT", "R32G32_SINT", "R32G8X24_TYPELESS",
        "D32_FLOAT_S8X24_UINT", "R32_FLOAT_X8X24_TYPELESS", "X32_TYPELESS_G8X24_UINT", "R10G10B10A2_TYPELESS",
        "R10G10B10A2_UNORM", "R10G10B10A2_UINT", "R11G11B10_FLOAT", "R8G8B8A8_TYPELESS", "R8G8B8A8_UNORM",
        "R8G8B8A8_UNORM_SRGB", "R8G8B8A8_UINT", "R8G8B8A8_SNORM", "R8G8B8A8_SINT", "R16G16_TYPELESS",
        "R16G16_FLOAT", "R16G16_UNORM", "R16G16_UINT", "R16G16_SNORM", "R16G16_SINT", "R32_TYPELESS",
        "D32_FLOAT", "R32_FLOAT", "R32_UINT", "R32_SINT", "R24G8_TYPELESS", "D24_UNORM_S8_UINT",
        "R24_UNORM_X8_TYPELESS", "X24_TYPELESS_G8_UINT", "R8G8_TYPELESS", "R8G8_UNORM", "R8G8_UINT",
        "R8G8_SNORM", "R8G8_SINT", "R16_TYPELESS", "R16_FLOAT", "D16_UNORM", "R16_UNORM", "R16_UINT",
        "R16_SNORM", "R16_SINT", "R8_TYPELESS", "R8_UNORM", "R8_UINT", "R8_SNORM", "R8_SINT", "A8_UNORM",
        "R1_UNORM", "R9G9B9E5_SHAREDEXP", "R8G8_B8G8_UNORM", "G8R8_G8B8_UNORM", "BC1_TYPELESS", "BC1_UNORM",
        "BC1_UNORM_SRGB", "BC2_TYPELESS", "BC2_UNORM", "BC2_UNORM_SRGB", "BC3_TYPELESS", "BC3_UNORM",
        "BC3_UNORM_SRGB", "BC4_TYPELESS", "BC4_UNORM", "BC4_SNORM", "BC5_TYPELESS", "BC5_UNORM", "BC5_SNORM",
        "B5G6R5_UNORM", "B5G5R5A1_UNORM", "B8G8R8A8_UNORM", "B8G8R8X8_UNORM", "R10G10B10_XR_BIAS_A2_UNORM",
        "B8G8R8A8_TYPELESS", "B8G8R8A8_UNORM_SRGB", "B8G8R8X8_TYPELESS", "B8G8R8X8_UNORM_SRGB", "BC6H_TYPELESS",
        "BC6H_UF16", "BC6H_SF16", "BC7_TYPELESS", "BC7_UNORM", "BC7_UNORM_SRGB",
    ];
    match usize::try_from(f).ok().and_then(|i| NAMES.get(i)) {
        Some(n) => format!("{n}({f})"),
        None => format!("format {f}"),
    }
}

/// Whether a format is a block compressed one (BC1 to BC7).
pub(super) fn is_block_compressed(f: i32) -> bool {
    // BC1 to BC5 (70..=84) and BC6H, BC7 (94..=99); 85..=93 are the 565, 5551
    // and BGRA formats, which are not block compressed.
    (70..=84).contains(&f) || (94..=99).contains(&f)
}

/// A resource's dimension, size, format and layout.
pub(super) fn resource_text(d: &wire::Desc) -> String {
    let dim = match d.dimension {
        2 => "1D",
        3 => "2D",
        4 => "3D",
        _ => "?",
    };
    if d.dimension == D3D12_RESOURCE_DIMENSION_BUFFER.0 {
        return format!("buffer {:#x} bytes", d.width);
    }
    let layout = match d.layout {
        1 => "row-major",
        2 => "64KB-undefined-swizzle",
        3 => "64KB-standard-swizzle",
        _ => "layout-unknown",
    };
    let bc = if is_block_compressed(d.format) { " BLOCK-COMPRESSED" } else { "" };
    format!(
        "{dim} {}x{}x{} mips {} {}{bc} {layout} samples {}",
        d.width,
        d.height,
        if d.dimension == 4 { d.depth } else { 1 },
        d.mips,
        format_name(d.format),
        d.samples[0],
    )
}

/// A shader-4 component mapping (what a view's swizzle is): one letter per
/// output component, `0` and `1` for a forced value.
pub(super) fn mapping_text(m: u32) -> String {
    let one = |c: u32| ['r', 'g', 'b', 'a', '0', '1'].get(c as usize).copied().unwrap_or('?');
    let text: String = (0..4).map(|i| one((m >> (3 * i)) & 7)).collect();
    if text == "rgba" {
        text
    } else {
        format!("{text} (not identity)")
    }
}

/// The dimension of a view, by the kind of it (shader resource and unordered
/// access views number theirs apart).
pub(super) fn view_dimension(kind: u8, dim: u32) -> &'static str {
    // Depth views number theirs from 1D = 1 (no buffer); the others share the
    // buffer = 1, 1D = 2, 1D array = 3, 2D = 4 ... 3D = 8 order.
    if kind == slot::DSV {
        return match dim {
            1 => "1D",
            2 => "1D array",
            3 => "2D",
            4 => "2D array",
            5 => "2D multisampled",
            6 => "2D multisampled array",
            _ => "?",
        };
    }
    match (kind, dim) {
        (_, 1) => "buffer",
        (_, 2) => "1D",
        (_, 3) => "1D array",
        (slot::SRV | slot::UAV | slot::RTV, 4) => "2D",
        (slot::SRV | slot::UAV | slot::RTV, 5) => "2D array",
        (slot::SRV | slot::UAV | slot::RTV, 6) => "2D multisampled",
        (slot::SRV | slot::UAV | slot::RTV, 7) => "2D multisampled array",
        (_, 8) => "3D",
        (slot::SRV, 9) => "cube",
        (slot::SRV, 10) => "cube array",
        _ => "?",
    }
}

/// Slots of a heap that root constants name when taken as the title's
/// bindless places: a multiple of 32 bytes' worth, above the first 64 slots
/// (the reserved ones), inside the heap. Each once.
pub(super) fn named_slots(values: &[u32], heap_count: u32) -> Vec<u32> {
    let mut out: Vec<u32> = Vec::new();
    for v in values {
        if v & 31 == 0 && v >> 5 >= 64 && v >> 5 < heap_count && !out.contains(&(v >> 5)) {
            out.push(v >> 5);
        }
    }
    out
}

impl Player {
    /// A heap slot as one line: kind, view format, dimension, swizzle, and
    /// what it is of.
    fn view_line(&self, s: &Slot) -> String {
        let word = |i: usize| {
            u32::from_le_bytes([s.desc[i * 4], s.desc[i * 4 + 1], s.desc[i * 4 + 2], s.desc[i * 4 + 3]])
        };
        let kind = ["empty", "cbv", "srv", "uav", "sampler", "rtv", "dsv"]
            .get(s.kind as usize)
            .copied()
            .unwrap_or("?");
        let of = match self.objects.get(&s.res) {
            Some(o) => {
                let r = &self.frame.resources[o.index];
                format!("#{} '{}' {}", s.res, r.name, resource_text(&r.desc))
            }
            None if s.res == NONE => "null".into(),
            None => format!("#{} (not there)", s.res),
        };
        match s.kind {
            slot::EMPTY => "never written".into(),
            slot::SAMPLER | slot::CBV => self.slot_text(s),
            _ if s.described == 0 => format!("{kind} of the whole resource: {of}"),
            slot::SRV => format!(
                "srv {} view {} swizzle {}: {of}",
                view_dimension(s.kind, word(1)),
                format_name(word(0) as i32),
                mapping_text(word(2)),
            ),
            _ => format!(
                "{kind} {} view {}: {of}",
                view_dimension(s.kind, word(1)),
                format_name(word(0) as i32),
            ),
        }
    }

    /// What command `command` of list `list` (numbered as in `--listing`) had
    /// bound, `most` slots of each table or constant-named place.
    pub(super) fn bound(&self, list: u32, command: usize, most: u32) -> Vec<String> {
        let mut here = 0;
        for (i, s) in self.frame.submits.iter().enumerate() {
            for &l in s.lists.iter().filter(|&&l| l != MISSING) {
                if here == list {
                    return self.bound_in(&self.commands[l as usize], command, i, most);
                }
                here += 1;
            }
        }
        Vec::new()
    }

    fn bound_in(&self, cmds: &[Cmd], command: usize, submit: usize, most: u32) -> Vec<String> {
        let Some(at) = cmds.get(command) else {
            return Vec::new();
        };
        let graphics = !matches!(at, Cmd::Dispatch { .. } | Cmd::DispatchMesh { .. });
        let mut heap = NONE;
        let mut binds: BTreeMap<u32, String> = BTreeMap::new();
        let mut tables: BTreeMap<u32, (u32, u32)> = BTreeMap::new();
        let mut constants: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        let mut targets = String::new();
        for c in &cmds[..command] {
            match c {
                Cmd::Heaps { heaps } => heap = heaps.first().copied().unwrap_or(NONE),
                Cmd::RootSignature { graphics: g, .. } if *g == graphics => {
                    binds.clear();
                    tables.clear();
                    constants.clear();
                }
                Cmd::RootView { graphics: g, kind, param, va } if *g == graphics => {
                    let kind = ["?", "cbv", "srv", "uav"].get(*kind as usize).copied().unwrap_or("?");
                    let text = match va {
                        Va::At { res, offset } => match self.objects.get(res) {
                            Some(o) => format!(
                                "{kind} #{res} '{}' {} +{offset:#x}",
                                self.frame.resources[o.index].name,
                                resource_text(&self.frame.resources[o.index].desc)
                            ),
                            None => format!("{kind} #{res} (not there) +{offset:#x}"),
                        },
                        Va::Null {} => format!("{kind} null"),
                        Va::Unknown { address } => format!("{kind} unknown {address:#x}"),
                    };
                    binds.insert(*param, text);
                }
                Cmd::Table { graphics: g, param, heap: h, slot } if *g == graphics => {
                    tables.insert(*param, (*h, *slot));
                }
                Cmd::Constants { graphics: g, param, offset, values } if *g == graphics => {
                    let all = constants.entry(*param).or_default();
                    // A root signature has at most 64 words; a bigger offset
                    // is a bad capture, not something to allocate for.
                    let end = *offset as usize + values.len();
                    if end > 64 {
                        continue;
                    }
                    if all.len() < end {
                        all.resize(end, 0);
                    }
                    all[*offset as usize..end].copy_from_slice(values);
                }
                Cmd::Targets { colors, depth } => {
                    targets = colors
                        .iter()
                        .chain(depth)
                        .map(|s| self.view_line(s))
                        .collect::<Vec<_>>()
                        .join("; ");
                }
                _ => {}
            }
        }
        let mut out = Vec::new();
        if graphics && !targets.is_empty() {
            out.push(format!("      targets: {targets}"));
        }
        for (param, text) in &binds {
            out.push(format!("      root [{param}] {text}"));
        }
        for (param, (h, first)) in &tables {
            out.push(format!("      root [{param}] table heap {h} slot {first}"));
            for k in 0..most {
                let s = self.slot_at(*h, first.saturating_add(k), submit);
                if s.kind != slot::EMPTY {
                    out.push(format!("        +{k}: {}", self.view_line(&s)));
                }
            }
        }
        let count = self
            .frame
            .descriptor_heaps
            .iter()
            .find(|h| h.id == heap)
            .map_or(0, |h| h.count);
        for (param, values) in &constants {
            out.push(format!("      root [{param}] constants {values:x?}"));
            for base in named_slots(values, count) {
                for k in 0..most {
                    let s = self.slot_at(heap, base + k, submit);
                    if s.kind != slot::EMPTY {
                        out.push(format!("        slot {base}+{k}: {}", self.view_line(&s)));
                    }
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn desc(dimension: i32, format: i32, layout: i32) -> wire::Desc {
        wire::Desc {
            dimension,
            alignment: 0,
            width: 1024,
            height: 512,
            depth: 1,
            mips: 11,
            format,
            samples: [1, 0],
            layout,
            flags: 0,
        }
    }

    #[test]
    fn formats_are_named() {
        assert_eq!(format_name(98), "BC7_UNORM(98)");
        assert_eq!(format_name(28), "R8G8B8A8_UNORM(28)");
        assert_eq!(format_name(300), "format 300");
        assert_eq!(format_name(-1), "format -1");
        assert!(is_block_compressed(77) && !is_block_compressed(28));
        assert!(is_block_compressed(99) && is_block_compressed(94));
        // B8G8R8A8_UNORM and B5G6R5_UNORM are not block compressed.
        assert!(!is_block_compressed(87) && !is_block_compressed(85) && !is_block_compressed(93));
    }

    #[test]
    fn textures_are_described() {
        assert_eq!(
            resource_text(&desc(3, 98, 2)),
            "2D 1024x512x1 mips 11 BC7_UNORM(98) BLOCK-COMPRESSED 64KB-undefined-swizzle samples 1"
        );
        assert!(resource_text(&desc(1, 0, 1)).starts_with("buffer 0x400"));
        assert!(resource_text(&desc(3, 28, 3)).contains("64KB-standard-swizzle"));
    }

    #[test]
    fn swizzles_are_read() {
        // The default mapping: r, g, b, a.
        assert_eq!(mapping_text(0x1688), "rgba");
        // b, g, r, a: a swapped pair of channels.
        let bgra = 2 | 1 << 3 | 3 << 9;
        assert_eq!(mapping_text(bgra), "bgra (not identity)");
        // Red, green, blue from their own, alpha forced to one.
        assert_eq!(&mapping_text(1 << 3 | 2 << 6 | 5 << 9)[..4], "rgb1");
        assert_eq!(&mapping_text(4 | 4 << 3 | 4 << 6 | 5 << 9)[..4], "0001");
    }

    #[test]
    fn views_have_dimensions() {
        assert_eq!(view_dimension(slot::SRV, 4), "2D");
        assert_eq!(view_dimension(slot::SRV, 9), "cube");
        assert_eq!(view_dimension(slot::UAV, 8), "3D");
        assert_eq!(view_dimension(slot::UAV, 9), "?");
        // Render views: 2D is 4. Depth views: 2D is 3 and 2D array 4.
        assert_eq!(view_dimension(slot::RTV, 4), "2D");
        assert_eq!(view_dimension(slot::DSV, 3), "2D");
        assert_eq!(view_dimension(slot::DSV, 4), "2D array");
    }

    #[test]
    fn constants_name_slots() {
        // 64 << 5 is the first slot that counts; 3 is not a multiple of 32;
        // one lies past the heap; one is repeated.
        let v = [64 << 5, 3, 100 << 5, 64 << 5, 5000 << 5, 10 << 5];
        assert_eq!(named_slots(&v, 1000), vec![64, 100]);
    }
}
