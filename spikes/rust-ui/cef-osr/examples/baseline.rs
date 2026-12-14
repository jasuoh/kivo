//! Baseline without any toolkit: CEF OSR browser only, frames are dropped after the copy.
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

fn main() {
    if let Some(code) = cef_osr::run_subprocess_if_needed() {
        std::process::exit(code);
    }
    cef_osr::init();
    let url = std::env::var("SPIKE_URL").unwrap_or_else(|_| "http://127.0.0.1:8765/".into());
    let osr = cef_osr::Osr::create(&url, 1040, 780, 1.0);
    cef_osr::spawn_stats(osr, Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
    std::thread::sleep(std::time::Duration::from_secs(
        std::env::var("SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(20),
    ));
    std::process::exit(0);
}
