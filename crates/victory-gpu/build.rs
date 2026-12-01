//! Fingerprints the shader translator, so that cached translations
//! (`src/shader_cache.rs`) last until the translator itself changes and not
//! only until the next build of anything.

use std::path::{Path, PathBuf};

fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            files(&path, out);
        } else {
            out.push(path);
        }
    }
}

fn main() {
    let here = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_default());
    let crates = here.join("..");
    let root = crates.join("..");
    // The translator, what it is built from, and the form entries are kept in.
    let mut all = vec![
        crates.join("victory-shader/Cargo.toml"),
        here.join("src/shader_cache.rs"),
        root.join("Cargo.lock"),
        root.join("rust-toolchain.toml"),
    ];
    let source = crates.join("victory-shader/src");
    println!("cargo:rerun-if-changed={}", source.display());
    files(&source, &mut all);
    all.sort();
    let mut hash = blake3::Hasher::new();
    for path in &all {
        println!("cargo:rerun-if-changed={}", path.display());
        // Names and line endings as they are in every checkout.
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let bytes: Vec<u8> = std::fs::read(path).unwrap_or_default().into_iter().filter(|&b| b != 13).collect();
        hash.update(name.as_bytes());
        hash.update(&(bytes.len() as u64).to_le_bytes());
        hash.update(&bytes);
    }
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rustc-env=VICTORY_TRANSLATOR={}", hash.finalize().to_hex());
    dlss(&root);
    streamline(&root);
}

/// NVIDIA's Streamline SDK (DLSS Frame Generation, `src/fg.rs`): nothing is linked, its DLLs are loaded at
/// run time and only with `VICTORY_FRAME_GEN=1`. Where they are looked for by default: `third_party/streamline`
/// (`scripts/streamline/fetch.sh` puts them there), or the folder `VICTORY_STREAMLINE_SDK` names.
fn streamline(root: &Path) {
    println!("cargo:rerun-if-env-changed=VICTORY_STREAMLINE_SDK");
    let sdk = std::env::var_os("VICTORY_STREAMLINE_SDK")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("third_party/streamline"));
    println!("cargo:rustc-env=VICTORY_STREAMLINE_SDK={}", sdk.display());
}

/// NVIDIA's DLSS SDK, if the user fetched it (`scripts/dlss/fetch.sh` puts it
/// in `third_party/dlss`, or `VICTORY_DLSS_SDK` names another folder): its
/// static library is linked and `cfg(dlss)` turns `src/dlss.rs` on. Without
/// it the build is as before and `VICTORY_DLSS=1` says DLSS is not built in.
/// The SDK's license forbids putting it under an open-source license, and
/// this program is GPL: a build with it is for the user's own machine only.
fn dlss(root: &Path) {
    println!("cargo::rustc-check-cfg=cfg(dlss)");
    println!("cargo:rerun-if-env-changed=VICTORY_DLSS_SDK");
    let sdk = std::env::var_os("VICTORY_DLSS_SDK")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("third_party/dlss"));
    let lib = sdk.join("lib/Windows_x86_64/x64");
    println!("cargo:rerun-if-changed={}", lib.display());
    let windows = std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows");
    if !windows || !lib.join("nvsdk_ngx_d.lib").is_file() {
        return;
    }
    println!("cargo:rustc-link-search=native={}", lib.display());
    // The variant for the dynamic C runtime, as Rust links it.
    println!("cargo:rustc-link-lib=static=nvsdk_ngx_d");
    println!("cargo:rustc-cfg=dlss");
    // Where the feature's DLL (`nvngx_dlss.dll`) is looked for by default.
    let dll = sdk.join("lib/Windows_x86_64/rel");
    println!("cargo:rustc-env=VICTORY_DLSS_DLL_DIR={}", dll.display());
}
