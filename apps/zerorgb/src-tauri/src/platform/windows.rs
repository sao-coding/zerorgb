use std::path::Path;

/// Open `dir` in the file manager without waiting for it.
pub fn open_folder(dir: &Path) -> std::io::Result<()> {
    // explorer.exe returns exit code 1 even on success, so only spawn failures are errors.
    std::process::Command::new("explorer")
        .arg(dir)
        .spawn()
        .map(drop)
}

/// Not installed with the NSIS installer? That installer puts `uninstall.exe` into the install
/// folder next to the executable; a portable zip never has it. Documented in
/// docs/plugin-store.md.
pub fn is_portable() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| !d.join("uninstall.exe").is_file()))
        .unwrap_or(true)
}
