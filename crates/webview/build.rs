//! cef-dll-sys copies libcef.so and the CEF resources into `target/<profile>/`; examples live
//! one level below, in `target/<profile>/examples/`, so they get an `$ORIGIN/..` rpath (the
//! same trick as `app/build.rs`, without `LD_LIBRARY_PATH`).

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        println!("cargo::rustc-link-arg-examples=-Wl,-rpath,$ORIGIN/..");
    }
}
