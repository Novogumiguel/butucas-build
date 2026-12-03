//! `VICTORY_NATIVE_PASSES` (off by default, read once): programs of the title replaced by hand-made DXIL.
//!
//! `VICTORY_NATIVE_PASSES=1` reads `<VICTORY_DATA_DIR>/native-passes`; any other value but `0` is the folder.
//! A file `<hash>.dxil` there stands in for the translation of the shader whose hash the logs and the replay
//! name it by (`Shader::hash`; the same file name `victory replay --shaders <folder>` takes, so a program is tried in
//! the replay and then live from one folder). The replacement must bind what the translation binds: the root
//! signature is made from the translation's description of the shader (`Shader::translated`), not from the
//! file, so the registers, spaces and root constants of the native code follow the translation's (dump it with
//! `VICTORY_SHADER_SAVE` or `victory replay --dump`). A pipeline the driver refuses with the file is not made
//! at all, as with any code it refuses: test a file in the replay first, which falls back to the recorded code.
//! The pipeline library keys pipelines by their code bytes, so a replacement never loads the old pipeline.
//! The files are title-derived and live outside the repository (asset policy).
//!
//! Read on the thread that makes the pipeline, once per hash. The stats line is the info line
//! `native passes: swapped` (hash, bytes, running count).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

static SWAPPED: AtomicU64 = AtomicU64::new(0);

fn folder() -> Option<&'static PathBuf> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| {
        let v = std::env::var_os("VICTORY_NATIVE_PASSES").filter(|v| !v.is_empty() && v != "0")?;
        let dir = if v == "1" {
            let Some(data) = std::env::var_os("VICTORY_DATA_DIR").filter(|d| !d.is_empty()) else {
                tracing::warn!("native passes: VICTORY_NATIVE_PASSES=1 needs VICTORY_DATA_DIR (or give the folder); off");
                return None;
            };
            PathBuf::from(data).join("native-passes")
        } else {
            PathBuf::from(v)
        };
        tracing::info!(folder = %dir.display(), "native passes: on");
        Some(dir)
    })
    .as_ref()
}

/// The hand-made code for the shader with this hash, if the folder has a file for it.
pub(crate) fn code(hash: &str) -> Option<Arc<Vec<u8>>> {
    let dir = folder()?;
    static READ: OnceLock<Mutex<HashMap<String, Option<Arc<Vec<u8>>>>>> = OnceLock::new();
    let mut read = READ.get_or_init(Mutex::default).lock().unwrap_or_else(|e| e.into_inner());
    read.entry(hash.to_owned())
        .or_insert_with(|| {
            let bytes = std::fs::read(dir.join(format!("{hash}.dxil"))).ok()?;
            let n = SWAPPED.fetch_add(1, Ordering::Relaxed) + 1;
            tracing::info!(hash, bytes = bytes.len(), count = n, "native passes: swapped");
            Some(Arc::new(bytes))
        })
        .clone()
}
