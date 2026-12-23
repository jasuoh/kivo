//! cef-dll-sys copies libcef.so and the CEF resources next to the binary in
//! `target/<profile>/`; an `$ORIGIN` rpath lets `cargo run` find them without
//! `LD_LIBRARY_PATH`. The build date goes into the binary for the outdated notice (#29).

use std::time::{SystemTime, UNIX_EPOCH};

fn main() {
    build_time();
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        println!("cargo::rustc-link-arg-bins=-Wl,-rpath,$ORIGIN");
    }
}

/// `KIVO_BUILD_TIME` (Unix seconds): `SOURCE_DATE_EPOCH` for a reproducible build, else now. A
/// change to `Cargo.lock`, which pins CEF and with it the built-in security data, renews it.
fn build_time() {
    println!("cargo::rerun-if-env-changed=SOURCE_DATE_EPOCH");
    for path in ["build.rs", "src", "../Cargo.lock"] {
        println!("cargo::rerun-if-changed={path}");
    }
    let time = match std::env::var("SOURCE_DATE_EPOCH") {
        Ok(epoch) => epoch
            .parse()
            .expect("SOURCE_DATE_EPOCH must be Unix seconds"),
        Err(_) => SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("the clock is before 1970")
            .as_secs(),
    };
    println!("cargo::rustc-env=KIVO_BUILD_TIME={time}");
}
