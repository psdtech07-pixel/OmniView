//! OmniView desktop entry point.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod components;
mod panels;
mod shell;
mod themes;
mod views;
mod workspace;

use std::path::PathBuf;

use anyhow::Context as _;
use gpui::{
    App, Bounds, Focusable, QuitMode, SharedString, TitlebarOptions, WindowBounds, WindowOptions,
    prelude::*, px, size,
};

use crate::commands::default_keybindings;
use crate::shell::OmniViewShell;

fn main() -> anyhow::Result<()> {
    let cli_paths: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();

    gpui_platform::application()
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx: &mut App| {
            cx.bind_keys(default_keybindings());

            let bounds = Bounds::centered(None, size(px(1220.), px(780.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some(SharedString::from("OmniView")),
                    ..Default::default()
                }),
                ..Default::default()
            };

            let opening = cx.open_window(options, move |window, cx| {
                let shell = cx.new(|cx| OmniViewShell::new(cli_paths, cx));
                let focus = shell.read(cx).focus_handle(cx);
                window.focus(&focus, cx);
                shell
            });

            cx.spawn(async move |cx| {
                if let Err(error) = opening.await.context("failed to open OmniView main window") {
                    tracing::error!("{error:#}");
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();

            cx.activate(true);
        });

    Ok(())
}
