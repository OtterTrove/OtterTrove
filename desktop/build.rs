#[path = "../shared/check_version.rs"]
mod version;

fn main() {
    version::check_version();
    tauri_build::build()
}
