//! Per-user Windows registration. The default itself is chosen in Windows Settings.
use anyhow::{Context, Result, ensure};
use std::{ffi::OsStr, os::windows::ffi::OsStrExt, path::Path, ptr};
use windows_sys::{
    Win32::{
        System::Registry::{
            HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_NONE, REG_OPTION_NON_VOLATILE, REG_SZ,
            RegCloseKey, RegCreateKeyExW, RegSetValueExW,
        },
        UI::Shell::{
            ASSOCF_NONE, ASSOCSTR_EXECUTABLE, AssocQueryStringW, SHCNE_ASSOCCHANGED, SHCNF_IDLIST,
            SHChangeNotify, ShellExecuteW,
        },
        UI::WindowsAndMessaging::SW_SHOWNORMAL,
    },
    w,
};

const PROG_ID: &str = "BoringTorrent.Torrent";
const MAGNET_PROG_ID: &str = "BoringTorrent.Magnet";
const REGISTERED_NAME: &str = "BoringTorrent";
const CAPABILITIES: &str = r"Software\BoringTorrent\Capabilities";

fn wide(value: impl AsRef<OsStr>) -> Vec<u16> {
    value.as_ref().encode_wide().chain(Some(0)).collect()
}

struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        unsafe { RegCloseKey(self.0) };
    }
}

fn set_value(root: HKEY, key: &str, name: &str, value: Option<&OsStr>) -> Result<()> {
    let mut handle = ptr::null_mut();
    let status = unsafe {
        RegCreateKeyExW(
            root,
            wide(key).as_ptr(),
            0,
            ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            ptr::null(),
            &mut handle,
            ptr::null_mut(),
        )
    };
    ensure!(
        status == 0,
        "Не удалось зарегистрировать приложение: {}",
        std::io::Error::from_raw_os_error(status as i32)
    );
    let handle = Key(handle);
    let data = value.map(wide).unwrap_or_default();
    let status = unsafe {
        RegSetValueExW(
            handle.0,
            wide(name).as_ptr(),
            0,
            if value.is_some() { REG_SZ } else { REG_NONE },
            data.as_ptr().cast(),
            (data.len() * 2) as u32,
        )
    };
    ensure!(
        status == 0,
        "Не удалось записать регистрацию: {}",
        std::io::Error::from_raw_os_error(status as i32)
    );
    Ok(())
}

fn open_command(executable: &Path) -> std::ffi::OsString {
    let mut command = std::ffi::OsString::from("\"");
    command.push(executable);
    command.push("\" \"%1\"");
    command
}

fn icon_location(executable: &Path, resource_id: u16) -> std::ffi::OsString {
    let mut icon = std::ffi::OsString::from("\"");
    icon.push(executable);
    // A negative index addresses the resource ID, independent of icon ordering.
    icon.push(format!("\",-{resource_id}"));
    icon
}

fn register_at(root: HKEY, executable: &Path) -> Result<()> {
    let program = format!(r"Software\Classes\{PROG_ID}");
    let command = open_command(executable);
    let magnet = format!(r"Software\Classes\{MAGNET_PROG_ID}");
    let app_icon = icon_location(executable, 1);
    let document_icon = icon_location(executable, 2);
    let application = format!(
        r"Software\Classes\Applications\{}",
        executable
            .file_name()
            .context("Не найдено имя приложения")?
            .to_string_lossy()
    );
    for (key, name, value) in [
        (program.clone(), "", OsStr::new("Торрент-файл")),
        (magnet.clone(), "", OsStr::new("Magnet-ссылка")),
        (magnet.clone(), "URL Protocol", OsStr::new("")),
        (format!(r"{magnet}\DefaultIcon"), "", app_icon.as_os_str()),
        (
            format!(r"{magnet}\shell\open\command"),
            "",
            command.as_os_str(),
        ),
        (
            format!(r"{program}\DefaultIcon"),
            "",
            document_icon.as_os_str(),
        ),
        (
            format!(r"{program}\shell\open\command"),
            "",
            command.as_os_str(),
        ),
        (
            application.clone(),
            "FriendlyAppName",
            OsStr::new(crate::APP_NAME),
        ),
        (
            format!(r"{application}\DefaultIcon"),
            "",
            document_icon.as_os_str(),
        ),
        (
            format!(r"{application}\shell\open\command"),
            "",
            command.as_os_str(),
        ),
        (
            format!(r"{application}\SupportedTypes"),
            ".torrent",
            OsStr::new(""),
        ),
        (
            CAPABILITIES.into(),
            "ApplicationName",
            OsStr::new(crate::APP_NAME),
        ),
        (
            CAPABILITIES.into(),
            "ApplicationDescription",
            OsStr::new("Загрузка и раздача торрентов"),
        ),
        (CAPABILITIES.into(), "ApplicationIcon", app_icon.as_os_str()),
        (
            format!(r"{CAPABILITIES}\FileAssociations"),
            ".torrent",
            OsStr::new(PROG_ID),
        ),
        (
            format!(r"{CAPABILITIES}\URLAssociations"),
            "magnet",
            OsStr::new(MAGNET_PROG_ID),
        ),
        (
            r"Software\RegisteredApplications".into(),
            REGISTERED_NAME,
            OsStr::new(CAPABILITIES),
        ),
    ] {
        set_value(root, &key, name, Some(value))?;
    }
    set_value(
        root,
        r"Software\Classes\.torrent\OpenWithProgids",
        PROG_ID,
        None,
    )
}

pub(crate) fn register() -> Result<()> {
    register_at(HKEY_CURRENT_USER, &std::env::current_exe()?)?;
    // Do not write .torrent's default value or the protected UserChoice key.
    unsafe {
        SHChangeNotify(
            SHCNE_ASSOCCHANGED as i32,
            SHCNF_IDLIST,
            ptr::null(),
            ptr::null(),
        )
    };
    Ok(())
}

pub(crate) fn is_default() -> Result<bool> {
    let mut length = 0;
    unsafe {
        AssocQueryStringW(
            ASSOCF_NONE,
            ASSOCSTR_EXECUTABLE,
            w!(".torrent"),
            w!("open"),
            ptr::null_mut(),
            &mut length,
        );
    }
    if length == 0 {
        return Ok(false);
    }
    let mut buffer = vec![0; length as usize];
    let status = unsafe {
        AssocQueryStringW(
            ASSOCF_NONE,
            ASSOCSTR_EXECUTABLE,
            w!(".torrent"),
            w!("open"),
            buffer.as_mut_ptr(),
            &mut length,
        )
    };
    ensure!(
        status >= 0,
        "Не удалось проверить приложение по умолчанию ({status:#x})"
    );
    use std::os::windows::ffi::OsStringExt;
    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    let associated = std::path::PathBuf::from(std::ffi::OsString::from_wide(&buffer[..end]));
    let current = std::fs::canonicalize(std::env::current_exe()?)?;
    Ok(std::fs::canonicalize(associated).is_ok_and(|path| path == current))
}

pub(crate) fn open_settings() -> Result<()> {
    register()?;
    let result = unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            w!("open"),
            w!("ms-settings:defaultapps?registeredAppUser=BoringTorrent"),
            ptr::null(),
            ptr::null(),
            SW_SHOWNORMAL,
        )
    } as isize;
    ensure!(
        result > 32,
        "Не удалось открыть настройки Windows (код {result})"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Registry::{
        KEY_ALL_ACCESS, RRF_RT_REG_SZ, RegDeleteTreeW, RegGetValueW,
    };

    #[test]
    fn registration_updates_paths_without_replacing_user_defaults() {
        struct TestKey {
            key: Key,
            path: String,
        }
        impl Drop for TestKey {
            fn drop(&mut self) {
                unsafe {
                    RegDeleteTreeW(HKEY_CURRENT_USER, wide(&self.path).as_ptr());
                }
            }
        }
        let path = format!(
            r"Software\BoringTorrent-AssociationTest-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let mut key = ptr::null_mut();
        assert_eq!(
            unsafe {
                RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    wide(&path).as_ptr(),
                    0,
                    ptr::null(),
                    REG_OPTION_NON_VOLATILE,
                    KEY_ALL_ACCESS,
                    ptr::null(),
                    &mut key,
                    ptr::null_mut(),
                )
            },
            0
        );
        let root = TestKey {
            key: Key(key),
            path,
        };
        let read = |path: &str, name: &str| {
            let mut buffer = [0u16; 2048];
            let mut size = std::mem::size_of_val(&buffer) as u32;
            assert_eq!(
                unsafe {
                    RegGetValueW(
                        root.key.0,
                        wide(path).as_ptr(),
                        wide(name).as_ptr(),
                        RRF_RT_REG_SZ,
                        ptr::null_mut(),
                        buffer.as_mut_ptr().cast(),
                        &mut size,
                    )
                },
                0
            );
            String::from_utf16(&buffer[..size as usize / 2 - 1]).unwrap()
        };
        let choice =
            r"Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\.torrent\UserChoice";
        set_value(
            root.key.0,
            r"Software\Classes\.torrent",
            "",
            Some(OsStr::new("Other.Torrent")),
        )
        .unwrap();
        set_value(
            root.key.0,
            choice,
            "ProgId",
            Some(OsStr::new("Other.Torrent")),
        )
        .unwrap();
        set_value(
            root.key.0,
            choice,
            "Hash",
            Some(OsStr::new("preserve-user-choice")),
        )
        .unwrap();
        register_at(root.key.0, Path::new(r"C:\Old\BoringTorrent.exe")).unwrap();
        let relocated = Path::new(r"D:\Программы с пробелами\BoringTorrent.exe");
        register_at(root.key.0, relocated).unwrap();
        assert_eq!(
            read(r"Software\RegisteredApplications", REGISTERED_NAME),
            CAPABILITIES
        );
        assert_eq!(
            read(&format!(r"{CAPABILITIES}\FileAssociations"), ".torrent"),
            PROG_ID
        );
        assert_eq!(
            read(&format!(r"{CAPABILITIES}\URLAssociations"), "magnet"),
            MAGNET_PROG_ID
        );
        assert_eq!(
            read(
                r"Software\Classes\BoringTorrent.Magnet\shell\open\command",
                ""
            ),
            open_command(relocated).to_str().unwrap()
        );
        assert_eq!(
            read(
                r"Software\Classes\BoringTorrent.Torrent\shell\open\command",
                ""
            ),
            open_command(relocated).to_str().unwrap()
        );
        assert_eq!(
            read(
                r"Software\Classes\Applications\BoringTorrent.exe\shell\open\command",
                ""
            ),
            open_command(relocated).to_str().unwrap()
        );
        assert_eq!(read(r"Software\Classes\.torrent", ""), "Other.Torrent");
        let expected_document_icon = format!("\"{}\",-2", relocated.display());
        assert_eq!(
            read(r"Software\Classes\BoringTorrent.Torrent\DefaultIcon", ""),
            expected_document_icon
        );
        assert_eq!(
            read(
                r"Software\Classes\Applications\BoringTorrent.exe\DefaultIcon",
                ""
            ),
            expected_document_icon
        );
        assert_eq!(
            read(CAPABILITIES, "ApplicationIcon"),
            format!("\"{}\",-1", relocated.display())
        );
        assert_eq!(read(choice, "ProgId"), "Other.Torrent");
        assert_eq!(read(choice, "Hash"), "preserve-user-choice");
    }

    #[test]
    fn shell_command_quotes_unicode_paths_and_argument() {
        assert_eq!(
            open_command(Path::new(r"C:\Программы\Torrent Client\BoringTorrent.exe")),
            OsStr::new(r#""C:\Программы\Torrent Client\BoringTorrent.exe" "%1""#)
        );
    }
}
