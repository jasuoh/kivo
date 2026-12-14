//! The browser binary. Every Chromium process (browser, renderer, GPU, utility)
//! runs this executable; `execute_process` returns early for the sub-processes.

mod bridge;
mod cef_app;
mod keys;
mod layout;
mod profile;
mod scheme;

use cef::{CefString, ImplCommandLine, Settings, api_hash, args::Args, sys};
use std::{env, path::PathBuf, process::ExitCode};

/// Built chrome UI: `$BROWSER_UI_DIR`, else `ui/dist` of this checkout.
fn ui_dir() -> PathBuf {
    env::var_os("BROWSER_UI_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../ui/dist")))
}

fn main() -> ExitCode {
    let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);

    let args = Args::new();
    let Some(cmd_line) = args.as_cmd_line() else {
        eprintln!("failed to parse the command line");
        return ExitCode::FAILURE;
    };
    let is_browser_process = cmd_line.has_switch(Some(&CefString::from("type"))) != 1;

    let mut app = cef_app::new_app(bridge::start_url(env::args().skip(1)), ui_dir());

    // Sub-processes run to completion here and return their exit code.
    let code = cef::execute_process(
        Some(args.as_main_args()),
        Some(&mut app),
        std::ptr::null_mut(),
    );
    if !is_browser_process {
        return ExitCode::from(code.clamp(0, 255) as u8);
    }

    if !ui_dir().join("index.html").is_file() {
        eprintln!(
            "chrome UI not built: {} is missing (run `npm run build --prefix ui`)",
            ui_dir().join("index.html").display()
        );
    }

    let Some(root) = profile::root_cache_path(env::var_os("XDG_DATA_HOME"), env::var_os("HOME"))
    else {
        eprintln!("cannot find a profile directory: set XDG_DATA_HOME or HOME");
        return ExitCode::FAILURE;
    };
    let cache = root.join("profile");
    if let Err(error) = std::fs::create_dir_all(&cache) {
        eprintln!("cannot create {}: {error}", cache.display());
        return ExitCode::FAILURE;
    }
    let settings = Settings {
        root_cache_path: CefString::from(root.to_string_lossy().as_ref()),
        cache_path: CefString::from(cache.to_string_lossy().as_ref()),
        ..Default::default()
    };

    if cef::initialize(
        Some(args.as_main_args()),
        Some(&settings),
        Some(&mut app),
        std::ptr::null_mut(),
    ) != 1
    {
        eprintln!("CEF failed to initialize");
        return ExitCode::FAILURE;
    }
    cef::run_message_loop();
    cef::shutdown();
    ExitCode::SUCCESS
}
