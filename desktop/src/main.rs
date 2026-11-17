#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(windows)]
mod associations;
mod branding;
mod download_settings;
mod interface;
#[cfg(windows)]
mod launch;
mod library;
mod open_request;
mod platform;
mod speed_history;
mod tag_color;
#[cfg(windows)]
mod tray;

use eframe::egui;
use library::{Command, Theme, View};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc::UnboundedSender;

const APP_NAME: &str = "boringTorrent";

fn main() -> eframe::Result<()> {
    let paths: Vec<_> = std::env::args_os()
        .skip(1)
        .map(open_request::OpenRequest::from_argument)
        .collect::<anyhow::Result<_>>()
        .map_err(|error| eframe::Error::AppCreation(error.into()))?;
    #[cfg(windows)]
    let instance = match launch::Instance::acquire(&paths) {
        Ok(Some(instance)) => instance,
        Ok(None) => return Ok(()),
        Err(error) => {
            rfd::MessageDialog::new()
                .set_title(APP_NAME)
                .set_description(format!("{error:#}"))
                .set_level(rfd::MessageLevel::Error)
                .show();
            return Ok(());
        }
    };
    let pending_files = Arc::new(Mutex::new(paths.into_iter().collect()));
    #[cfg(windows)]
    let default_app = interface::DefaultAppPrompt::startup();
    let (commands, view, worker) = library::start();
    let shutdown = commands.clone();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 812.0])
            .with_min_inner_size([640.0, 420.0])
            .with_drag_and_drop(true)
            .with_decorations(!cfg!(windows))
            .with_icon(branding::window_icon()),
        ..Default::default()
    };
    #[cfg(windows)]
    let instance_ref = &instance;
    let result = eframe::run_native(
        APP_NAME,
        options,
        Box::new(move |cc| {
            interface::configure(&cc.egui_ctx);
            Ok(Box::new(Desktop {
                #[cfg(windows)]
                _launch_window: Some(instance_ref.attach(cc, Arc::clone(&pending_files))?),
                pending_files,
                #[cfg(windows)]
                default_app,
                commands,
                view,
                list: interface::TorrentList::default(),
                dialogs: interface::Dialogs::default(),
                search: String::new(),
                details_fraction: None,
                detail_tab: interface::DetailTab::Files,
                sidebar_collapsed: false,
                disk_space: interface::DiskSpace::default(),
                theme: Theme::Automatic,
                #[cfg(windows)]
                tray: tray::Tray::attach(cc),
            }))
        }),
    );
    let _ = shutdown.send(Command::Exit);
    let _ = worker.join();
    result
}

struct Desktop {
    pending_files: Arc<Mutex<std::collections::VecDeque<open_request::OpenRequest>>>,
    #[cfg(windows)]
    _launch_window: Option<launch::Window>,
    #[cfg(windows)]
    default_app: interface::DefaultAppPrompt,
    commands: UnboundedSender<Command>,
    view: Arc<Mutex<View>>,
    list: interface::TorrentList,
    dialogs: interface::Dialogs,
    search: String,
    details_fraction: Option<f32>,
    detail_tab: interface::DetailTab,
    sidebar_collapsed: bool,
    disk_space: interface::DiskSpace,
    theme: Theme,
    #[cfg(windows)]
    tray: Option<tray::Tray>,
}
