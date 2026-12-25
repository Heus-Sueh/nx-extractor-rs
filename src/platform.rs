use std::path::{Path, PathBuf};

use directories::{BaseDirs, ProjectDirs};

/// Return the directory containing the running executable (or the `.AppImage` file on Linux).
pub fn exe_dir() -> PathBuf {
    if let Some(appimage) = std::env::var_os("APPIMAGE")
        && let Some(parent) = Path::new(&appimage).parent()
    {
        return parent.to_path_buf();
    }
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
}

/// True when running in portable mode (`portable` / `portable.txt` or `settings.json` next to the binary).
pub fn is_portable_mode() -> bool {
    let dir = bundle_or_exe_dir();
    dir.join("portable").is_file()
        || dir.join("portable.txt").is_file()
        || dir.join("settings.json").is_file()
}

/// Return the directory adjacent to a macOS `.app` bundle if running inside one, else [`exe_dir`].
pub fn bundle_or_exe_dir() -> PathBuf {
    let dir = exe_dir();
    let s = dir.to_string_lossy();
    if s.contains(".app/Contents/MacOS")
        && let Some(bundle_parent) = dir.parent().and_then(Path::parent).and_then(Path::parent)
    {
        return bundle_parent.to_path_buf();
    }
    dir
}

/// Cross-platform config directory for `settings.json`.
/// Uses the executable directory when running in portable mode.
pub fn config_dir() -> PathBuf {
    if is_portable_mode() {
        return bundle_or_exe_dir();
    }
    if let Some(dirs) = ProjectDirs::from("", "", "nx-extractor-rs") {
        return dirs.config_dir().to_path_buf();
    }
    exe_dir()
}

/// Cross-platform local data directory.
pub fn data_local_dir() -> PathBuf {
    if is_portable_mode() {
        return bundle_or_exe_dir();
    }
    if let Some(dirs) = ProjectDirs::from("", "", "nx-extractor-rs") {
        return dirs.data_local_dir().to_path_buf();
    }
    exe_dir()
}

/// Default output folder for extracted/converted/patched artifacts.
pub fn default_output_dir(subfolder: &str) -> PathBuf {
    if is_portable_mode() {
        return bundle_or_exe_dir().join(subfolder);
    }
    let exe = exe_dir();
    let in_mac_bundle = exe.to_string_lossy().contains(".app/Contents/MacOS");
    let in_appimage = std::env::var_os("APPIMAGE").is_some();
    let in_system_bin = cfg!(target_os = "linux")
        && (exe.starts_with("/usr") || exe.starts_with("/opt") || exe.starts_with("/bin"));

    if (in_mac_bundle || in_appimage || in_system_bin)
        && let Some(base) = BaseDirs::new()
    {
        return base.home_dir().join("nx-extractor-rs").join(subfolder);
    }
    exe.join(subfolder)
}

/// Search common locations for `prod.keys` and optional `title.keys`.
pub fn detect_keys() -> (Option<PathBuf>, Option<PathBuf>) {
    let mut candidates = vec![bundle_or_exe_dir(), exe_dir()];
    if let Some(base) = BaseDirs::new() {
        candidates.push(base.home_dir().join(".switch"));
    }

    for dir in candidates {
        let prod = dir.join("prod.keys");
        if prod.is_file() {
            let title = dir.join("title.keys");
            return (Some(prod), title.is_file().then_some(title));
        }
    }
    (None, None)
}

/// Open a directory in the native OS file manager (Explorer, Finder, or xdg-open).
pub fn open_in_file_manager(path: &Path) -> std::io::Result<()> {
    open::that(path)
}

/// Query available free disk space (in bytes) on the volume containing `dir`.
/// Returns `None` if it cannot be queried (e.g., network share or missing mount).
pub fn available_disk_space(dir: &Path) -> Option<u64> {
    let existing = first_existing_ancestor(dir)?;
    available_disk_space_impl(&existing)
}

fn first_existing_ancestor(path: &Path) -> Option<PathBuf> {
    let mut cur = path.to_path_buf();
    loop {
        if cur.exists() {
            return Some(cur);
        }
        if !cur.pop() {
            return None;
        }
    }
}

#[cfg(unix)]
fn available_disk_space_impl(path: &Path) -> Option<u64> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let c_path = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c_path` is a valid NUL-terminated path and `stat` is valid writable memory.
    let rc = unsafe { libc::statvfs(c_path.as_ptr(), &mut stat) };
    if rc != 0 {
        return None;
    }
    Some((stat.f_bavail as u64).saturating_mul(stat.f_frsize as u64))
}

#[cfg(windows)]
fn available_disk_space_impl(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut free_bytes_available: u64 = 0;
    // SAFETY: `wide` is NUL-terminated UTF-16 and `free_bytes_available` is valid writable memory.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free_bytes_available,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return None;
    }
    Some(free_bytes_available)
}

#[cfg(not(any(unix, windows)))]
fn available_disk_space_impl(_path: &Path) -> Option<u64> {
    None
}
