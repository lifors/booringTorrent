use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{cell::Cell, mem::size_of, ptr::null_mut};
use windows_sys::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        UI::{
            Shell::{
                DefSubclassProc, NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE,
                NIM_SETVERSION, NIN_SELECT, NOTIFYICON_VERSION_4, NOTIFYICONDATAW,
                RemoveWindowSubclass, SetWindowSubclass, Shell_NotifyIconW,
            },
            WindowsAndMessaging::{
                AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, HICON, ICON_BIG,
                ICON_SMALL, IDI_APPLICATION, IsIconic, LoadIconW, MF_STRING, PostMessageW,
                RegisterWindowMessageW, SW_HIDE, SW_RESTORE, SW_SHOW, SendMessageW,
                SetForegroundWindow, SetMenuDefaultItem, ShowWindow, TPM_NONOTIFY, TPM_RETURNCMD,
                TPM_RIGHTBUTTON, TrackPopupMenu, WM_APP, WM_CLOSE, WM_CONTEXTMENU, WM_GETICON,
                WM_LBUTTONUP, WM_NCDESTROY, WM_NULL, WM_RBUTTONUP, WM_SHOWWINDOW,
            },
        },
    },
    w,
};

const TRAY_EVENT: u32 = WM_APP + 41;
const KEY_SELECT: u32 = NIN_SELECT | 1;
const ICON_ID: u32 = 1;
const OPEN: u32 = 1;
const EXIT: u32 = 2;

pub(crate) struct Tray(Box<TrayState>);

struct TrayState {
    window: Cell<HWND>,
    taskbar_created: u32,
    registered: Cell<bool>,
    version4: Cell<bool>,
    exiting: Cell<bool>,
}

impl Tray {
    pub fn attach(context: &eframe::CreationContext<'_>) -> Option<Self> {
        let RawWindowHandle::Win32(handle) = context.window_handle().ok()?.as_raw() else {
            return None;
        };
        Self::attach_window(handle.hwnd.get() as HWND)
    }

    fn attach_window(window: HWND) -> Option<Self> {
        // The subclass lives on the window's UI thread and references this stable Box allocation.
        let state = Box::new(TrayState {
            window: Cell::new(window),
            taskbar_created: unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) },
            registered: Cell::new(false),
            version4: Cell::new(false),
            exiting: Cell::new(false),
        });
        let data = &*state as *const TrayState as usize;
        if unsafe { SetWindowSubclass(window, Some(window_message), ICON_ID as usize, data) } == 0 {
            return None;
        }
        Some(Self(state))
    }

    pub fn close(&self, ctx: &eframe::egui::Context) -> bool {
        if self.0.exiting.get() {
            return true;
        }
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::CancelClose);
        self.hide()
    }

    fn hide(&self) -> bool {
        if !self.0.add_icon() {
            return false;
        }
        // The registered icon can restore the window even while egui stops painting it.
        unsafe {
            ShowWindow(self.0.window.get(), SW_HIDE);
        }
        true
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        let window = self.0.window.get();
        if !window.is_null() {
            self.0.remove_icon();
            unsafe {
                RemoveWindowSubclass(window, Some(window_message), ICON_ID as usize);
            }
        }
    }
}

impl TrayState {
    fn icon_data(&self) -> NOTIFYICONDATAW {
        // All optional fields start null or zero as required by Shell_NotifyIcon.
        let mut data: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = self.window.get();
        data.uID = ICON_ID;
        data
    }

    fn add_icon(&self) -> bool {
        if self.registered.get() {
            return true;
        }
        let mut data = self.icon_data();
        data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        data.uCallbackMessage = TRAY_EVENT;
        data.hIcon = unsafe {
            let icon = SendMessageW(data.hWnd, WM_GETICON, ICON_SMALL as usize, 0) as HICON;
            let icon = if icon.is_null() {
                SendMessageW(data.hWnd, WM_GETICON, ICON_BIG as usize, 0) as HICON
            } else {
                icon
            };
            if icon.is_null() {
                LoadIconW(null_mut(), IDI_APPLICATION)
            } else {
                icon
            }
        };
        let mut tip = [0; 128];
        for (target, character) in tip.iter_mut().zip(crate::APP_NAME.encode_utf16()) {
            *target = character;
        }
        data.szTip = tip;
        if unsafe { Shell_NotifyIconW(NIM_ADD, &data) } == 0 {
            return false;
        }
        self.registered.set(true);
        data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        self.version4
            .set(unsafe { Shell_NotifyIconW(NIM_SETVERSION, &data) } != 0);
        true
    }

    fn remove_icon(&self) {
        if self.registered.replace(false) {
            unsafe {
                Shell_NotifyIconW(NIM_DELETE, &self.icon_data());
            }
        }
    }

    fn restore(&self) {
        self.remove_icon();
        let window = self.window.get();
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
    }

    fn menu(&self, coordinates: WPARAM) {
        let window = self.window.get();
        let menu = unsafe { CreatePopupMenu() };
        if menu.is_null() {
            return;
        }
        unsafe {
            AppendMenuW(menu, MF_STRING, OPEN as usize, w!("Открыть окно"));
            AppendMenuW(menu, MF_STRING, EXIT as usize, w!("Выход"));
            SetMenuDefaultItem(menu, OPEN, 0);
        }
        let mut point = POINT {
            x: (coordinates as u16 as i16) as i32,
            y: ((coordinates >> 16) as u16 as i16) as i32,
        };
        if !self.version4.get() || (point.x == -1 && point.y == -1) {
            unsafe {
                GetCursorPos(&mut point);
            }
        }
        let command = unsafe {
            SetForegroundWindow(window);
            let selected = TrackPopupMenu(
                menu,
                TPM_NONOTIFY | TPM_RETURNCMD | TPM_RIGHTBUTTON,
                point.x,
                point.y,
                0,
                window,
                std::ptr::null(),
            );
            DestroyMenu(menu);
            PostMessageW(window, WM_NULL, 0, 0);
            selected as u32
        };
        match command {
            OPEN => self.restore(),
            EXIT => self.exit(),
            _ => {}
        }
    }

    fn exit(&self) {
        self.exiting.set(true);
        // A visible window lets eframe process the final close and stop the worker cleanly.
        self.restore();
        unsafe {
            PostMessageW(self.window.get(), WM_CLOSE, 0, 0);
        }
    }
}

unsafe extern "system" fn window_message(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    // SetWindowSubclass supplies the live allocation. Cell allows nested window messages.
    let state = unsafe { &*(data as *const TrayState) };
    if message == WM_NCDESTROY {
        state.remove_icon();
        state.window.set(null_mut());
        unsafe {
            RemoveWindowSubclass(window, Some(window_message), ICON_ID as usize);
        }
    } else if message == WM_SHOWWINDOW && wparam != 0 {
        state.remove_icon();
    } else if state.taskbar_created != 0
        && message == state.taskbar_created
        && state.registered.replace(false)
    {
        if !state.add_icon() {
            state.restore();
        }
    } else if message == TRAY_EVENT && state.registered.get() {
        match (lparam as u32) & 0xffff {
            NIN_SELECT | KEY_SELECT | WM_LBUTTONUP => state.restore(),
            WM_CONTEXTMENU | WM_RBUTTONUP => state.menu(wparam),
            _ => {}
        }
        return 0;
    }
    unsafe { DefSubclassProc(window, message, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, IsWindowVisible, SW_SHOWNOACTIVATE, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_POPUP,
    };

    #[test]
    #[ignore = "requires the interactive Windows notification area"]
    fn closing_hides_restoring_reopens_and_exit_allows_shutdown() {
        struct TestWindow(HWND);
        impl Drop for TestWindow {
            fn drop(&mut self) {
                unsafe {
                    DestroyWindow(self.0);
                }
            }
        }
        // An offscreen window owned by this test thread, with no application data or focus.
        let window = TestWindow(unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("STATIC"),
                w!("Torrent tray test"),
                WS_POPUP,
                -10000,
                -10000,
                32,
                32,
                null_mut(),
                null_mut(),
                null_mut(),
                std::ptr::null(),
            )
        });
        assert!(!window.0.is_null());
        let tray = Tray::attach_window(window.0).unwrap();
        unsafe {
            ShowWindow(window.0, SW_SHOWNOACTIVATE);
        }
        assert_ne!(unsafe { IsWindowVisible(window.0) }, 0);
        let ctx = eframe::egui::Context::default();
        let output = ctx.run(Default::default(), |ctx| {
            assert!(tray.close(ctx), "Explorer rejected the notification icon");
        });
        assert!(
            output.viewport_output[&eframe::egui::ViewportId::ROOT]
                .commands
                .contains(&eframe::egui::ViewportCommand::CancelClose)
        );
        assert_eq!(unsafe { IsWindowVisible(window.0) }, 0);
        assert!(tray.0.registered.get());
        unsafe {
            SendMessageW(window.0, TRAY_EVENT, 0, NIN_SELECT as LPARAM);
        }
        assert_ne!(unsafe { IsWindowVisible(window.0) }, 0);
        assert!(!tray.0.registered.get());
        let _ = ctx.run(Default::default(), |ctx| assert!(tray.close(ctx)));
        assert_eq!(unsafe { IsWindowVisible(window.0) }, 0);
        tray.0.exit();
        assert_ne!(unsafe { IsWindowVisible(window.0) }, 0);
        assert!(!tray.0.registered.get());
        let output = ctx.run(Default::default(), |ctx| assert!(tray.close(ctx)));
        assert!(
            !output.viewport_output[&eframe::egui::ViewportId::ROOT]
                .commands
                .contains(&eframe::egui::ViewportCommand::CancelClose)
        );
    }
}
