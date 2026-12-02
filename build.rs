fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=build.rs");

    #[cfg(windows)]
    {
        ensure_resource_compiler_in_path();

        let mut res = winres::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("FileDescription", "파일 비교 분석기");
        res.set("ProductName", "파일 비교 분석기");
        res.set("FileVersion", env!("CARGO_PKG_VERSION"));
        res.set("ProductVersion", env!("CARGO_PKG_VERSION"));
        res.set("LegalCopyright", "Copyright (c) 2026 zagk");

        if let Err(err) = res.compile() {
            panic!("Windows 리소스 컴파일 실패: {err}");
        }
    }
}

/// `rc.exe`가 PATH에 없으면 Windows SDK 설치 경로에서 찾아 PATH에 추가한다.
#[cfg(windows)]
fn ensure_resource_compiler_in_path() {
    let has_rc = std::process::Command::new("where")
        .arg("rc.exe")
        .output()
        .map(|out| out.status.success())
        .unwrap_or(false);
    if has_rc {
        return;
    }

    let Some(program_files) = std::env::var_os("ProgramFiles(x86)") else {
        return;
    };
    let root = std::path::PathBuf::from(program_files)
        .join("Windows Kits")
        .join("10")
        .join("bin");

    let mut candidates = Vec::new();
    if let Ok(entries) = std::fs::read_dir(root) {
        for entry in entries.flatten() {
            let rc = entry.path().join("x64").join("rc.exe");
            if rc.is_file() {
                candidates.push(rc);
            }
        }
    }
    candidates.sort();

    if let Some(rc) = candidates.pop() {
        if let Some(dir) = rc.parent() {
            let mut paths = vec![dir.to_path_buf()];
            paths.extend(std::env::split_paths(
                &std::env::var_os("PATH").unwrap_or_default(),
            ));
            if let Ok(joined) = std::env::join_paths(paths) {
                std::env::set_var("PATH", joined);
            }
        }
    }
}
