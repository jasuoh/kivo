//! cef-dll-sys copies libcef.so and the CEF resources next to the binary in
//! `target/<profile>/`; an `$ORIGIN` rpath lets `cargo run` find them without
//! `LD_LIBRARY_PATH`.

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        println!("cargo::rustc-link-arg-bins=-Wl,-rpath,$ORIGIN");
    }
}
