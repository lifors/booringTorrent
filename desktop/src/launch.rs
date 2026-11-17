//! Forward Explorer launches to the window that owns this user's library.
use crate::open_request::OpenRequest;
use anyhow::{Context, Result, bail, ensure};
use eframe::egui;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    cell::Cell,
    collections::VecDeque,
    fs::{File, OpenOptions, TryLockError},
    hash::{Hash, Hasher},
    ptr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, HWND, LPARAM, LRESULT, WPARAM},
    System::{DataExchange::COPYDATASTRUCT, Threading::CreateMutexW},
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            FindWindowExW, GetPropW, IsIconic, RemovePropW, SMTO_ABORTIFHUNG, SW_RESTORE, SW_SHOW,
            SendMessageTimeoutW, SetForegroundWindow, SetPropW, ShowWindow, WM_COPYDATA,
            WM_NCDESTROY,
        },
    },
};

const MESSAGE_TAG: usize = 0x42544631;
const SUBCLASS: usize = 0x42544631;
const MAX_MESSAGE: usize = 1024 * 1024;
pub(crate) type Pending = Arc<Mutex<VecDeque<OpenRequest>>>;

struct InstallerGuard(HANDLE);
impl Drop for InstallerGuard {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

impl InstallerGuard {
    fn acquire() -> Result<Self> {
        let handle = unsafe {
            CreateMutexW(
                ptr::null(),
                0,
                windows_sys::w!("Local\\BoringTorrent.Desktop.Running"),
            )
        };
        ensure!(
            !handle.is_null(),
            "Не удалось защитить клиент от обновления во время работы"
        );
        Ok(Self(handle))
    }
}

pub(crate) struct Instance {
    _installer_guard: InstallerGuard,
    _lock: File,
    property: Vec<u16>,
}

impl Instance {
    /// None means the existing process accepted the entire request.
    pub(crate) fn acquire(paths: &[OpenRequest]) -> Result<Option<Self>> {
        let installer_guard = InstallerGuard::acquire()?;
        let folder = crate::platform::settings_folder()?;
        std::fs::create_dir_all(&folder)?;
        let folder = std::fs::canonicalize(folder)?;
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        folder.hash(&mut hash);
        let property: Vec<u16> = format!("BoringTorrent.OpenFiles.{:x}", hash.finish())
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(folder.join("desktop.lock"))?;
        let payload = serde_json::to_vec(paths)?;
        ensure!(
            payload.len() <= MAX_MESSAGE && paths.len() <= 256,
            "Слишком много файлов для одного запуска"
        );
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match lock.try_lock() {
                Ok(()) => {
                    return Ok(Some(Self {
                        _installer_guard: installer_guard,
                        _lock: lock,
                        property,
                    }));
                }
                Err(TryLockError::WouldBlock) => {}
                Err(TryLockError::Error(error)) => return Err(error.into()),
            }
            let mut window = ptr::null_mut();
            loop {
                window =
                    unsafe { FindWindowExW(ptr::null_mut(), window, ptr::null(), ptr::null()) };
                if window.is_null() {
                    break;
                }
                if unsafe { GetPropW(window, property.as_ptr()) }.is_null() {
                    continue;
                }
                let data = COPYDATASTRUCT {
                    dwData: MESSAGE_TAG,
                    cbData: payload.len() as u32,
                    lpData: payload.as_ptr().cast_mut().cast(),
                };
                let mut accepted = 0;
                let sent = unsafe {
                    SendMessageTimeoutW(
                        window,
                        WM_COPYDATA,
                        0,
                        &data as *const _ as LPARAM,
                        SMTO_ABORTIFHUNG,
                        2000,
                        &mut accepted,
                    )
                };
                if sent != 0 && accepted == 1 {
                    return Ok(None);
                }
                // Delivery after a timeout is ambiguous; never retry and duplicate an add dialog.
                bail!(
                    "Открытый BoringTorrent не ответил. Вернитесь в его окно и повторите открытие файла."
                );
            }
            ensure!(
                Instant::now() < deadline,
                "BoringTorrent уже запущен, но его окно пока недоступно. Повторите открытие файла."
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    pub(crate) fn attach(
        &self,
        context: &eframe::CreationContext<'_>,
        pending: Pending,
    ) -> Result<Window> {
        let RawWindowHandle::Win32(handle) = context.window_handle()?.as_raw() else {
            bail!("Не найдено окно Windows");
        };
        Window::attach_window(
            handle.hwnd.get() as HWND,
            self.property.clone(),
            context.egui_ctx.clone(),
            pending,
        )
    }
}

pub(crate) struct Window(Box<WindowState>);
struct WindowState {
    window: Cell<HWND>,
    property: Vec<u16>,
    context: egui::Context,
    pending: Pending,
}

impl Window {
    fn attach_window(
        window: HWND,
        property: Vec<u16>,
        context: egui::Context,
        pending: Pending,
    ) -> Result<Self> {
        let state = Box::new(WindowState {
            window: Cell::new(window),
            property,
            context,
            pending,
        });
        ensure!(
            unsafe {
                SetWindowSubclass(
                    window,
                    Some(window_message),
                    SUBCLASS,
                    &*state as *const _ as usize,
                )
            } != 0,
            "Не удалось подключить открытие торрент-файлов"
        );
        let instance = Self(state);
        ensure!(
            unsafe {
                SetPropW(
                    window,
                    instance.0.property.as_ptr(),
                    std::ptr::dangling_mut(),
                )
            } != 0,
            "Не удалось зарегистрировать окно клиента"
        );
        Ok(instance)
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        let window = self.0.window.get();
        if !window.is_null() {
            unsafe {
                RemovePropW(window, self.0.property.as_ptr());
                RemoveWindowSubclass(window, Some(window_message), SUBCLASS);
            }
        }
    }
}

fn decode_request(payload: &[u8]) -> Result<Vec<OpenRequest>> {
    ensure!(payload.len() <= MAX_MESSAGE, "Слишком большой запрос");
    let paths: Vec<OpenRequest> =
        serde_json::from_slice(payload).context("Неверный запрос открытия")?;
    ensure!(paths.len() <= 256, "Слишком много запросов открытия");
    Ok(paths)
}

unsafe extern "system" fn window_message(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    let state = unsafe { &*(data as *const WindowState) };
    if message == WM_COPYDATA && lparam != 0 {
        // Windows copies and owns this buffer for the duration of WM_COPYDATA.
        let request = unsafe { &*(lparam as *const COPYDATASTRUCT) };
        if request.dwData != MESSAGE_TAG
            || request.cbData as usize > MAX_MESSAGE
            || request.lpData.is_null()
        {
            return 0;
        }
        let payload = unsafe {
            std::slice::from_raw_parts(request.lpData.cast::<u8>(), request.cbData as usize)
        };
        let Ok(paths) = decode_request(payload) else {
            return 0;
        };
        let Ok(mut pending) = state.pending.lock() else {
            return 0;
        };
        if pending.len() + paths.len() > 256 {
            return 0;
        }
        pending.extend(paths);
        drop(pending);
        unsafe {
            ShowWindow(
                window,
                if IsIconic(window) != 0 {
                    SW_RESTORE
                } else {
                    SW_SHOW
                },
            );
            SetForegroundWindow(window);
        }
        state.context.request_repaint();
        return 1;
    }
    if message == WM_NCDESTROY {
        unsafe {
            RemovePropW(window, state.property.as_ptr());
            RemoveWindowSubclass(window, Some(window_message), SUBCLASS);
        }
        state.window.set(ptr::null_mut());
    }
    unsafe { DefSubclassProc(window, message, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use windows_sys::{
        Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, IsWindowVisible, SendMessageW, WS_EX_NOACTIVATE,
            WS_EX_TOOLWINDOW, WS_POPUP,
        },
        w,
    };

    #[test]
    fn window_receives_requests_restores_and_keeps_files_in_order() {
        struct TestWindow(HWND);
        impl Drop for TestWindow {
            fn drop(&mut self) {
                unsafe {
                    DestroyWindow(self.0);
                }
            }
        }
        let window = TestWindow(unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("STATIC"),
                w!("Torrent launch test"),
                WS_POPUP,
                -10000,
                -10000,
                32,
                32,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            )
        });
        assert!(!window.0.is_null());
        let pending = Pending::default();
        let receiver = Window::attach_window(
            window.0,
            "BoringTorrent.Test".encode_utf16().chain(Some(0)).collect(),
            egui::Context::default(),
            Arc::clone(&pending),
        )
        .unwrap();
        assert_eq!(unsafe { IsWindowVisible(window.0) }, 0);
        let send = |bytes: &[u8]| {
            let data = COPYDATASTRUCT {
                dwData: MESSAGE_TAG,
                cbData: bytes.len() as u32,
                lpData: bytes.as_ptr().cast_mut().cast(),
            };
            unsafe { SendMessageW(window.0, WM_COPYDATA, 0, &data as *const _ as LPARAM) }
        };
        assert_eq!(send(b"invalid"), 0);
        let first = PathBuf::from(r"C:\Торренты\Первый файл.torrent");
        let second = PathBuf::from(r"D:\Second.torrent");
        assert_eq!(send(&serde_json::to_vec(&[&first, &second]).unwrap()), 1);
        assert_ne!(unsafe { IsWindowVisible(window.0) }, 0);
        assert_eq!(send(b"[]"), 1);
        assert_eq!(
            *pending.lock().unwrap(),
            VecDeque::from([OpenRequest::Torrent(first), OpenRequest::Torrent(second)])
        );
        drop(receiver);
        assert!(unsafe { GetPropW(window.0, w!("BoringTorrent.Test")) }.is_null());
    }
    #[test]
    fn requests_preserve_multiple_unicode_paths_and_reject_invalid_input() {
        let paths = vec![
            PathBuf::from(r"C:\Торренты\Первый файл.torrent"),
            PathBuf::from(r"D:\second.torrent"),
        ];
        assert_eq!(
            decode_request(&serde_json::to_vec(&paths).unwrap()).unwrap(),
            paths
                .iter()
                .cloned()
                .map(OpenRequest::Torrent)
                .collect::<Vec<_>>()
        );
        assert!(decode_request(br#"["relative.torrent"]"#).is_err());
        assert!(decode_request(b"not json").is_err());
        assert!(decode_request(&vec![0; MAX_MESSAGE + 1]).is_err());
        assert!(
            decode_request(&serde_json::to_vec(&vec![paths[0].clone(); 257]).unwrap()).is_err()
        );
        assert!(decode_request(b"[]").unwrap().is_empty());
    }
}
