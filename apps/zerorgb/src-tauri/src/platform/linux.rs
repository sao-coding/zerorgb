use std::path::Path;

/// Open `dir` in the file manager without waiting for it.
pub fn open_folder(dir: &Path) -> std::io::Result<()> {
    let mut child = std::process::Command::new("xdg-open").arg(dir).spawn()?;
    // Reap it, or it stays a zombie.
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Not installed from a package that the updater can replace?
pub fn is_portable() -> bool {
    true
}
