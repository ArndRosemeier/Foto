// No console window behind the app on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Foto as a desktop app: starts the library server inside the app, then
//! opens a native window (WebView2 on Windows) on its desktop UI.

use foto_server::{AppState, Config};
use tauri::{WebviewUrl, WebviewWindowBuilder};

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    let config_path = Config::default_path();
    let config = Config::load_or_create(&config_path)?;
    let state = AppState::new(config, Some(config_path))?;

    tauri::Builder::default()
        .setup(move |app| {
            let port = tauri::async_runtime::block_on(foto_server::start(state.clone()))?;
            let url = format!("http://127.0.0.1:{port}/").parse()?;
            WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url))
                .title("Foto")
                .inner_size(1360.0, 880.0)
                .min_inner_size(900.0, 600.0)
                .background_color(tauri::window::Color(11, 13, 18, 255))
                .build()?;
            Ok(())
        })
        .run(tauri::generate_context!())?;
    Ok(())
}
