use std::borrow::Cow;

use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "frameworks/"]
struct BuiltInPackages;

/// Returns one embedded built-in framework file.
#[must_use]
pub fn get(path: &str) -> Option<Cow<'static, [u8]>> {
    BuiltInPackages::get(path).map(|file| file.data)
}

/// Lists all embedded built-in framework files.
#[must_use]
pub fn paths() -> Vec<String> {
    BuiltInPackages::iter().map(|path| path.into_owned()).collect()
}
