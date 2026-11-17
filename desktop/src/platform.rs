use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

pub(crate) fn settings_folder() -> Result<PathBuf> {
    #[cfg(windows)]
    let folder =
        std::env::var_os("LOCALAPPDATA").map(|root| PathBuf::from(root).join("TihiyTorrent"));
    #[cfg(target_os = "macos")]
    let folder = std::env::var_os("HOME").map(|root| mac_settings_folder(Path::new(&root)));
    #[cfg(not(any(windows, target_os = "macos")))]
    let folder = std::env::var_os("HOME").map(|root| PathBuf::from(root).join("TihiyTorrent"));
    folder.context("не найдена папка для настроек")
}

#[cfg(any(target_os = "macos", test))]
fn mac_settings_folder(home: &Path) -> PathBuf {
    home.join("Library/Application Support/BoringTorrent")
}

pub(crate) fn open_folder(path: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    let mut command = {
        let folder = path.to_string_lossy();
        let folder = folder
            .strip_prefix(r"\\?\UNC\")
            .map(|path| format!(r"\\{path}"))
            .unwrap_or_else(|| folder.trim_start_matches(r"\\?\").to_owned());
        let mut command = std::process::Command::new("explorer.exe");
        command.arg(folder);
        command
    };
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = std::process::Command::new("/usr/bin/open");
        command.arg("--").arg(path);
        command
    };
    #[cfg(not(any(windows, target_os = "macos")))]
    let mut command = {
        let mut command = std::process::Command::new("xdg-open");
        command.arg(path);
        command
    };
    let mut child = command.spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

pub(crate) const OPEN_SHORTCUT: &str = if cfg!(target_os = "macos") {
    "⌘O"
} else {
    "Ctrl+O"
};
pub(crate) const SEARCH_SHORTCUT: &str = if cfg!(target_os = "macos") {
    "⌘F"
} else {
    "Ctrl+F"
};

#[cfg(target_os = "macos")]
pub(crate) fn completion_sound() {
    // Wait off the worker/UI threads and reap afplay after the short system sound.
    std::thread::spawn(|| {
        let _ = std::process::Command::new("/usr/bin/afplay")
            .arg("/System/Library/Sounds/Glass.aiff")
            .status();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mac_settings_live_in_application_support() {
        assert_eq!(
            mac_settings_folder(Path::new("/Users/test user")),
            Path::new("/Users/test user/Library/Application Support/BoringTorrent")
        );
    }
}
