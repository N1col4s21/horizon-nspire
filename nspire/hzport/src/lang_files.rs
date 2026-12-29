//! Horizon's language table on the calculator: `lang::Language::load` over
//! the data folder (a trimmed en_us.json, see make-calc-data.sh), so the
//! menus' `Text::translate` and `lang::get` answer as on the PC.
use horizon_render_core::lang::{self, Language, ResourceSource};
use std::path::PathBuf;

struct Folder(PathBuf);
impl ResourceSource for Folder {
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        horizon_core::nspire_fs::read(&self.0.join(path)).ok()
    }
}

/// Loads en_us from `root` and makes it the current language.
pub fn load(root: &std::path::Path) {
    let folder = Folder(root.to_path_buf());
    lang::set(Language::load(&[&folder], lang::DEFAULT));
}

/// Only Horizon's own few strings, while a world is built (the table is
/// 4,000 strings the build's memory peak can use).
pub fn unload() {
    lang::set(Language::load(&[], lang::DEFAULT));
}
