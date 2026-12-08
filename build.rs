// The main thread on Windows (MSVC) gets a 1 MiB stack by default, too small
// for the large async state machines of the WhatsApp client. Give it 8 MiB,
// the same as the Tokio worker threads in main.rs.
fn main() {
    let target = std::env::var("TARGET").unwrap_or_default();
    if target.ends_with("windows-msvc") {
        println!("cargo:rustc-link-arg-bins=/STACK:8388608");
    }
    println!("cargo:rerun-if-changed=build.rs");
}
