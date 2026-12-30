// Embeds a manifest that makes Windows ask for administrator rights (UAC)
// when the program starts, replacing the Python "runas" relaunch.
//
// Set WINDOWS_TOOLS_NO_UAC=1 while building to leave it out, e.g. to use
// `cargo run` from a terminal that is not elevated.
fn main() {
    println!("cargo:rerun-if-env-changed=WINDOWS_TOOLS_NO_UAC");

    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_env != "msvc" || std::env::var_os("WINDOWS_TOOLS_NO_UAC").is_some() {
        return;
    }

    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-bins=/MANIFESTUAC:level='requireAdministrator'");
}
