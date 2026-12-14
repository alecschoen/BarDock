//! Puts the commit the build was made from into the exe (shown in log.txt's "started" line), so a log can be
//! matched to its build.
fn main() {
    let out = std::process::Command::new("git").args(["rev-parse", "--short", "HEAD"]).output();
    let mut commit = out.ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_else(|| "unknown".into());
    let dirty = std::process::Command::new("git").args(["status", "--porcelain", "--untracked-files=no"]).output();
    if dirty.map(|o| !o.stdout.is_empty()).unwrap_or(false) { commit.push('+'); }
    println!("cargo:rustc-env=BDRS_COMMIT={commit}");
    // Again after a commit (the log of HEAD grows) and after any edit, so the "+" for uncommitted changes is right.
    for p in [".git/logs/HEAD", ".git/index", "src", "Cargo.toml", "build.rs", "res"] { println!("cargo:rerun-if-changed={p}"); }
    version_info();
}

/// The version is Cargo.toml's, or BDRS_VERSION's when that's set (a test build that says it's a later one). It goes
/// into the code (BDRS_VERSION) and into the exe's version info, with BarDock's icon: the updater in 0.16 and earlier takes a release
/// only if its exe says it's the product "BarDock", and Explorer, the Start menu and the dock show the icon.
fn version_info() {
    println!("cargo:rerun-if-env-changed=BDRS_VERSION");
    let v = std::env::var("BDRS_VERSION").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| std::env::var("CARGO_PKG_VERSION").unwrap());
    let n: Vec<u32> = v.split('.').map(|p| p.parse().expect("BDRS_VERSION: numbers and dots")).collect();
    let (a, b, c) = (n[0], n.get(1).copied().unwrap_or(0), n.get(2).copied().unwrap_or(0));
    println!("cargo:rustc-env=BDRS_VERSION={a}.{b}.{c}");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") { return; }
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let ico = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("res/BarDock.ico");
    let rc = format!(r#"1 ICON "{ico}"
1 VERSIONINFO
FILEVERSION {a},{b},{c},0
PRODUCTVERSION {a},{b},{c},0
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "BarDock"
      VALUE "FileDescription", "BarDock"
      VALUE "FileVersion", "{a}.{b}.{c}.0"
      VALUE "InternalName", "BarDock"
      VALUE "OriginalFilename", "BarDock.exe"
      VALUE "ProductName", "BarDock"
      VALUE "ProductVersion", "{a}.{b}.{c}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#, ico = ico.display().to_string().replace('\\', "/"));
    std::fs::write(out.join("bardock.rc"), rc).unwrap();
    let obj = out.join("bardock-res.o");
    let ok = std::process::Command::new("x86_64-w64-mingw32-windres")
        .args(["-O", "coff", "-i"]).arg(out.join("bardock.rc")).arg("-o").arg(&obj).status();
    match ok {
        Ok(s) if s.success() => println!("cargo:rustc-link-arg={}", obj.display()),
        _ => println!("cargo:warning=windres failed: the exe has no icon or version info"),
    }
}
