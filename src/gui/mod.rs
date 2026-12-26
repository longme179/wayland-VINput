pub mod app;
pub mod diagnostics;
pub mod ipc_bridge;
pub mod niri_conflict;
pub mod pages;
pub mod prefs;
pub mod recorder;
pub mod theme;
pub mod validation;
pub mod widgets;

use std::path::Path;

use crate::cli::GuiPage;

pub fn run(socket: Option<&Path>, initial_page: GuiPage) -> Result<(), String> {
    app::run_app(socket, initial_page)
}
