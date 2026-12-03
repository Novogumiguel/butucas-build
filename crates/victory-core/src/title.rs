//! What is known of one title, read from files of the user's that are never in the repository.
//!
//! Places in an image, the bytes expected there, the names of programs that need care and the tables of a compression
//! format are facts about somebody else's work. They are not written in the source: they lie in a folder of the user's,
//! `VICTORY_TITLE_DIR`, or `title` in the data folder ([`crate::Config`]). Without it every lookup answers nothing, and
//! what asks for it is off.
//!
//! `title.toml` there is one flat table of quoted keys (`"draw.bake_pixel" = [".."]`): strings, lists of strings, whole
//! numbers, and bytes as hex in a string. It is read once.

use std::path::PathBuf;
use std::sync::OnceLock;

/// The folder the title's facts lie in, if there is one.
pub fn folder() -> Option<&'static PathBuf> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| {
        let named = std::env::var_os("VICTORY_TITLE_DIR").filter(|v| !v.is_empty()).map(PathBuf::from);
        named.or_else(|| crate::Config::load().ok().map(|c| c.data_dir.join("title"))).filter(|d| d.is_dir())
    })
    .as_ref()
}

fn table() -> &'static toml::Table {
    static TABLE: OnceLock<toml::Table> = OnceLock::new();
    TABLE.get_or_init(|| {
        let Some(path) = folder().map(|d| d.join("title.toml")) else { return toml::Table::new() };
        let Ok(text) = std::fs::read_to_string(&path) else { return toml::Table::new() };
        text.parse().unwrap_or_else(|e| {
            eprintln!("{}: not read ({e}); nothing is known of the title", path.display());
            toml::Table::new()
        })
    })
}

/// The contents of a file beside `title.toml`.
pub fn file(name: &str) -> Option<Vec<u8>> {
    std::fs::read(folder()?.join(name)).ok()
}

/// Whether the facts have this key, of any kind.
pub fn has(key: &str) -> bool {
    table().contains_key(key)
}

/// A list of strings; empty when it is not there.
pub fn list(key: &str) -> Vec<&'static str> {
    match table().get(key) {
        Some(toml::Value::Array(all)) => all.iter().filter_map(toml::Value::as_str).collect(),
        Some(toml::Value::String(one)) => vec![one],
        _ => Vec::new(),
    }
}

/// A string.
pub fn text(key: &str) -> Option<&'static str> {
    table().get(key)?.as_str()
}

/// A whole number (TOML takes `0x..` too).
pub fn number(key: &str) -> Option<u64> {
    table().get(key)?.as_integer().and_then(|n| u64::try_from(n).ok())
}

/// Bytes, written as hex (spaces between them are left out).
pub fn bytes(key: &str) -> Option<Vec<u8>> {
    hex(text(key)?)
}

/// [`bytes`] of exactly `N`.
pub fn array<const N: usize>(key: &str) -> Option<[u8; N]> {
    bytes(key)?.try_into().ok()
}

/// The bytes of a hex string.
pub fn hex(text: &str) -> Option<Vec<u8>> {
    let digits: Vec<u32> = text.chars().filter(|c| !c.is_whitespace()).map(|c| c.to_digit(16)).collect::<Option<_>>()?;
    digits.len().is_multiple_of(2).then(|| digits.chunks(2).map(|p| (p[0] << 4 | p[1]) as u8).collect())
}

/// What tells one set of facts from another, for caches that depend on them.
pub fn identity() -> Vec<u8> {
    folder().and_then(|d| std::fs::read(d.join("title.toml")).ok()).unwrap_or_default()
}
