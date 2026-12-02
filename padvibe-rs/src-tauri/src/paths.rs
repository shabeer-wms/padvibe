use std::path::{Path, PathBuf};

// Same folders Flutter's path_provider uses for getApplicationSupportDirectory(), so the
// existing database and audio library are found. Values come from the old project:
// windows/runner/Runner.rc (CompanyName, ProductName) and linux/CMakeLists.txt (APPLICATION_ID).
const MACOS_BUNDLE_ID: &str = "com.pro26.pads";
const WINDOWS_COMPANY: &str = "com.pro26";
const WINDOWS_PRODUCT: &str = "pads";
const LINUX_APPLICATION_ID: &str = "com.pro26.pads";

#[derive(Clone, Copy)]
pub enum Platform {
    MacOs,
    Windows,
    Linux,
}

/// `base` is `$HOME` on macOS, `%APPDATA%` on Windows and the XDG data home on Linux.
pub fn app_support_in(platform: Platform, base: &Path) -> PathBuf {
    match platform {
        Platform::MacOs => base.join("Library/Application Support").join(MACOS_BUNDLE_ID),
        Platform::Windows => base.join(WINDOWS_COMPANY).join(WINDOWS_PRODUCT),
        Platform::Linux => base.join(LINUX_APPLICATION_ID),
    }
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// When set (non-empty), ALL data (database, audio library, logs) lives in this directory.
pub const DATA_DIR_ENV: &str = "PADVIBE_DATA_DIR";

/// The data directory: `over` (the `PADVIBE_DATA_DIR` value) or the platform's app-support dir.
pub fn resolve_data_dir(over: Option<PathBuf>) -> PathBuf {
    over.unwrap_or_else(platform_dir)
}

pub fn app_support_dir() -> PathBuf {
    resolve_data_dir(env_path(DATA_DIR_ENV))
}

fn platform_dir() -> PathBuf {
    if cfg!(target_os = "macos") {
        app_support_in(Platform::MacOs, &env_path("HOME").unwrap_or_default())
    } else if cfg!(target_os = "windows") {
        app_support_in(Platform::Windows, &env_path("APPDATA").unwrap_or_default())
    } else {
        let data_home = env_path("XDG_DATA_HOME")
            .unwrap_or_else(|| env_path("HOME").unwrap_or_default().join(".local/share"));
        app_support_in(Platform::Linux, &data_home)
    }
}

pub fn db_path() -> PathBuf {
    app_support_dir().join("padvibe.db")
}

pub fn library_dir() -> PathBuf {
    library_dir_in(&app_support_dir())
}

/// The audio library inside the data directory `base`.
pub fn library_dir_in(base: &Path) -> PathBuf {
    base.join("pads_audio")
}

pub fn logs_dir() -> PathBuf {
    app_support_dir().join("logs")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macos_path_matches_flutter() {
        assert_eq!(
            app_support_in(Platform::MacOs, Path::new("/Users/me")),
            PathBuf::from("/Users/me/Library/Application Support/com.pro26.pads")
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_real_dir_is_under_home() {
        let home = std::env::var("HOME").unwrap();
        assert_eq!(
            platform_dir(),
            PathBuf::from(home).join("Library/Application Support/com.pro26.pads")
        );
    }

    #[test]
    fn windows_and_linux_paths_documented() {
        // Windows: path_provider uses %APPDATA%\<CompanyName>\<ProductName> from Runner.rc.
        assert_eq!(
            app_support_in(Platform::Windows, Path::new("C:/Users/me/AppData/Roaming")),
            Path::new("C:/Users/me/AppData/Roaming").join("com.pro26").join("pads")
        );
        // Linux: ~/.local/share/<APPLICATION_ID from linux/CMakeLists.txt>.
        assert_eq!(
            app_support_in(Platform::Linux, Path::new("/home/me/.local/share")),
            PathBuf::from("/home/me/.local/share/com.pro26.pads")
        );
    }

    #[test]
    fn data_dir_override() {
        assert_eq!(resolve_data_dir(Some(PathBuf::from("/tmp/pv"))), PathBuf::from("/tmp/pv"));
        assert_eq!(resolve_data_dir(None), platform_dir());
    }

    #[test]
    fn derived_dirs() {
        let base = app_support_dir();
        assert_eq!(db_path(), base.join("padvibe.db"));
        assert_eq!(library_dir(), base.join("pads_audio"));
        assert_eq!(logs_dir(), base.join("logs"));
    }
}
