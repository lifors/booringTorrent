use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct DownloadSettings {
    pub folders: BTreeMap<PathBuf, PathBuf>,
    pub quick_download: bool,
}

impl DownloadSettings {
    pub fn normalize(&mut self) {
        if self.folders.is_empty() {
            self.quick_download = false;
        }
    }

    pub fn quick_enabled(&self) -> bool {
        self.quick_download && !self.folders.is_empty()
    }

    pub fn set_folder(&mut self, drive: PathBuf, folder: PathBuf) -> Result<(), String> {
        if !folder_belongs_to_drive(&drive, &folder) {
            return Err(format!("Выберите папку на диске {}", drive.display()));
        }
        self.folders.insert(drive, folder);
        Ok(())
    }
}

fn folder_belongs_to_drive(drive: &Path, folder: &Path) -> bool {
    if !folder.is_absolute()
        || folder
            .components()
            .any(|part| part == std::path::Component::ParentDir)
    {
        return false;
    }
    #[cfg(windows)]
    {
        let normalize = |path: &Path| {
            path.to_string_lossy()
                .trim_start_matches(r"\\?\")
                .to_ascii_lowercase()
        };
        Path::new(&normalize(folder)).starts_with(normalize(drive))
    }
    #[cfg(not(windows))]
    {
        if drive == Path::new("/System/Volumes/Data") || drive == Path::new("/") {
            !folder.starts_with("/Volumes")
        } else {
            folder.starts_with(drive)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_download_requires_a_folder_and_turns_off_when_last_folder_is_removed() {
        let mut settings = DownloadSettings {
            quick_download: true,
            ..Default::default()
        };
        assert!(!settings.quick_enabled());
        settings.normalize();
        assert!(!settings.quick_download);
        settings
            .folders
            .insert(PathBuf::from("disk"), PathBuf::from("downloads"));
        settings.quick_download = true;
        assert!(settings.quick_enabled());
        settings.folders.clear();
        settings.normalize();
        assert!(!settings.quick_download);
    }

    #[cfg(windows)]
    #[test]
    fn folder_must_belong_to_the_selected_drive() {
        let mut settings = DownloadSettings::default();
        assert!(
            settings
                .set_folder("D:\\".into(), "d:\\Загрузки".into())
                .is_ok()
        );
        assert!(
            settings
                .set_folder("D:\\".into(), "C:\\Загрузки".into())
                .is_err()
        );
        assert!(
            settings
                .set_folder("D:\\".into(), "D:relative".into())
                .is_err()
        );
        assert!(
            settings
                .set_folder("D:\\".into(), "D:\\folder\\..\\other".into())
                .is_err()
        );
    }
}
