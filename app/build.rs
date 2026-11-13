use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=../icons/renote.ico");

    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let icon = manifest.join("../icons/renote.ico");
    let icon = icon.canonicalize().unwrap_or(icon);
    let version = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "1.0.0".into());
    let (major, minor, patch) = parse_version(&version);

    let rc = format!(
        r#"1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION {major},{minor},{patch},0
PRODUCTVERSION {major},{minor},{patch},0
FILEOS 0x40004
FILETYPE 0x1
BEGIN
    BLOCK "StringFileInfo"
    