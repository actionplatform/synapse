#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod docker;
mod gateway;
mod network;
mod session;
mod settings;
#[cfg(test)]
mod tests;

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use synapse_protocol::identity::create_nonce;
use tauri::webview::WebviewWindowBuilder;
use tauri::{App, Manager, RunEvent, Url, WebviewUrl};

use gateway::{Asset, Gateway};
use session::Session;

const WINDOW: &str = "main";
const SERVER_PORT: u16 = 7878;
const PREVIOUS_IDENTIFIER: &str = "io.actionplatform.synapse";
const TOOL_DIRS: [&str; 2] = ["/usr/local/bin", "/opt/homebrew/bin"];

const SENTRY_DSN: Option<&str> = option_env!("SYNAPSE_SENTRY_DSN");

type Shared = Arc<Mutex<Session>>;

/// Takes over the folder of the previous identifier, and stays in it when it cannot be moved.
fn data_dir(current: PathBuf) -> PathBuf {
    let previous = current.with_file_name(PREVIOUS_IDENTIFIER);

    if current.exists() || !previous.is_dir() {
        return current;
    }

    match std::fs::rename(&previous, &current) {
        Ok(()) => current,
        Err(_) => previous,
    }
}

fn setup(app: &mut App) -> Result<(), Box<dyn std::error::Error>> {
    let session: Shared = Arc::new(Mutex::new(Session::open(data_dir(app.path().app_data_dir()?), SERVER_PORT)));
    app.manage(session.clone());

    let key = create_nonce();
    let resolver = app.asset_resolver();
    let assets = move |path: &str| {
        resolver.get(path.to_string()).map(|asset| Asset {
            mime: asset.mime_type,
            bytes: asset.bytes,
        })
    };
    let router = Gateway::new(session, key.clone(), Box::new(assets))?.router();

    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    listener.set_nonblocking(true)?;

    let origin = Url::parse(&format!("http://{}", listener.local_addr()?))?;
    let allowed = origin.origin();

    tauri::async_runtime::spawn(async move {
        let served = match tokio::net::TcpListener::from_std(listener) {
            Ok(listener) => axum::serve(listener, router).await,
            Err(error) => Err(error),
        };

        if let Err(error) = served {
            eprintln!("the window lost its server: {error}");
        }
    });

    WebviewWindowBuilder::new(app, WINDOW, WebviewUrl::External(origin.join("/dashboard/nodes")?))
        .title("Synapse")
        .inner_size(1280.0, 820.0)
        .min_inner_size(420.0, 560.0)
        .initialization_script(format!("window.__SYNAPSE_DESKTOP__ = \"{key}\";"))
        .on_navigation(move |url| url.origin() == allowed || url.scheme() == "blob")
        .on_download(|_, _| true)
        .build()?;

    Ok(())
}

fn search_path(current: OsString) -> OsString {
    let mut dirs: Vec<PathBuf> = std::env::split_paths(&current).collect();

    for dir in TOOL_DIRS.map(PathBuf::from) {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }

    std::env::join_paths(dirs).unwrap_or(current)
}

fn main() {
    if cfg!(unix) {
        std::env::set_var("PATH", search_path(std::env::var_os("PATH").unwrap_or_default()));
    }

    synapse_telemetry::log();

    let _telemetry = synapse_telemetry::client(SENTRY_DSN, "synapse-desktop", env!("CARGO_PKG_VERSION"));

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(window) = app.get_webview_window(WINDOW) {
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }))
        .setup(setup)
        .build(tauri::generate_context!())
        .expect("the desktop app could not start");

    app.run(|app, event| {
        if let (RunEvent::Exit, Some(session)) = (event, app.try_state::<Shared>()) {
            gateway::lock(&session).close();
        }
    });
}
