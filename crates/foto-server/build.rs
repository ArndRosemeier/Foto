// The web UI is embedded from web/dist; make sure the folder exists so the
// server builds before the UI has been built (it then serves a notice).
fn main() {
    let dist = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/dist");
    std::fs::create_dir_all(&dist).ok();
    println!("cargo:rerun-if-changed=../../web/dist");
}
