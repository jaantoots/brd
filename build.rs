// Embedded UI lives in web/dist. Ensure it exists so the first build works without npm,
// and rebuild when it changes so release binaries pick up a fresh `npm run build`.
fn main() {
    std::fs::create_dir_all("web/dist").expect("create web/dist");
    println!("cargo:rerun-if-changed=web/dist");
}
