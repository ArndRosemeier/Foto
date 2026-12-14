//! `foto`: runs the library server and opens the desktop UI in the browser.
//!
//! foto [--library <folder>] [--port <n>] [--no-open]

use anyhow::Result;
use foto_server::{AppState, Config};
use std::path::PathBuf;

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    let mut args = std::env::args().skip(1);
    let config_path = Config::default_path();
    let mut config = Config::load_or_create(&config_path)?;
    let mut open_ui = true;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--library" => {
                config.library = PathBuf::from(args.next().expect("--library needs a folder"))
            }
            "--port" => {
                config.port = args
                    .next()
                    .and_then(|p| p.parse().ok())
                    .expect("--port needs a number")
            }
            "--no-open" => open_ui = false,
            "-h" | "--help" => {
                println!("foto [--library <folder>] [--port <n>] [--no-open]");
                return Ok(());
            }
            other => anyhow::bail!("unknown argument {other} (try --help)"),
        }
    }
    config.save(&config_path)?;
    let state = AppState::new(config, Some(config_path))?;
    let port = foto_server::start(state.clone()).await?;
    let local = format!("http://127.0.0.1:{port}/");
    println!("Foto is running.");
    println!("  Library:  {}", state.library().root().display());
    println!("  Desktop:  {local}");
    for url in state.phone_urls() {
        println!("  Phone:    {url}");
    }
    if open_ui {
        let _ = open::that_detached(&local);
    }
    tokio::signal::ctrl_c().await?;
    Ok(())
}
