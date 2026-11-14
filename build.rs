//! Carries the result of the last `cargo audit` into the binary, so the web
//! interface can show which libraries have known problems. `deploy/push.sh`
//! writes `target/audit.json` before building; without it the page says no
//! check was made.

use std::path::Path;

fn main() {
    let source = Path::new("target/audit.json");
    let out = Path::new(&std::env::var("OUT_DIR").expect("OUT_DIR")).join("audit.json");
    let text = std::fs::read_to_string(source).ok().filter(|t| t.trim_start().starts_with('{')).unwrap_or_else(|| "null".into());
    std::fs::write(out, text).expect("writing audit.json");
    println!("cargo:rerun-if-changed=target/audit.json");
    println!("cargo:rerun-if-changed=build.rs");
}
