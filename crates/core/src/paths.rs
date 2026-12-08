//! Platform-correct application paths.
//!
//! The layout follows `09-DESKTOP-APP-AND-STORAGE.md`:
//! - Windows: `%APPDATA%\DuoCast\`
//! - macOS: `~/Library/Application Support/DuoCast/`
//! - Linux: `$XDG_CONFIG_HOME/duocast/` (or `~/.config/duocast/`)
//!
//! Recordings are written outside the config directory, under the user's Videos
//! folder, because they are user documents rather than application state.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    pub config_dir: PathBuf,
    pub recordings_dir: PathBuf,
}

impl AppPaths {
    pub fn discover() -> Self {
        Self::for_env(
            std::env::var_os("APPDATA"),
            std::env::var_os("XDG_CONFIG_HOME"),
            home_dir(),
        )
    }

    /// Deterministic constructor used by tests and by `--data-dir`.
    pub fn for_env(
        appdata: Option<std::ffi::OsString>,
        xdg: Option<std::ffi::OsString>,
        home: Option<PathBuf>,
    ) -> Self {
        let home = home.unwrap_or_else(|| PathBuf::from("."));
        let _ = &xdg; // only used on Linux; silence the Windows/macOS warning.

        #[cfg(target_os = "windows")]
        let config_dir = appdata
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("AppData/Roaming"))
            .join("DuoCast");

        #[cfg(target_os = "macos")]
        let config_dir = home.join("Library/Application Support/DuoCast");

        #[cfg(all(unix, not(target_os = "macos")))]
        let config_dir = xdg
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"))
            .join("duocast");

        #[cfg(target_os = "windows")]
        let recordings_dir = home.join("Videos").join("DuoCast");

        #[cfg(target_os = "macos")]
        let recordings_dir = home.join("Movies").join("DuoCast");

        #[cfg(all(unix, not(target_os = "macos")))]
        let recordings_dir = home.join("Videos").join("DuoCast");

        Self {
            config_dir,
            recordings_dir,
        }
    }

    pub fn with_root(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        Self {
            recordings_dir: root.join("recordings"),
            config_dir: root,
        }
    }

    pub fn config_file(&self) -> PathBuf {
        self.config_dir.join("config.toml")
    }

    pub fn database_file(&self) -> PathBuf {
        self.config_dir.join("duocast.db")
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.config_dir.join("logs")
    }

    pub fn crash_dir(&self) -> PathBuf {
        self.config_dir.join("crash")
    }

    pub fn lock_file(&self, instance: &str) -> PathBuf {
        self.config_dir.join(format!("instance-{instance}.lock"))
    }

    pub fn ensure(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.config_dir)?;
        std::fs::create_dir_all(self.logs_dir())?;
        std::fs::create_dir_all(&self.recordings_dir)?;
        restrict_dir(&self.config_dir)?;
        Ok(())
    }

    pub fn ensure_parent(path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        Ok(())
    }
}

#[cfg(windows)]
fn restrict_dir(path: &Path) -> std::io::Result<()> {
    // Windows ACLs already scope %APPDATA% to the current user. Nothing to do.
    let _ = path;
    Ok(())
}

#[cfg(unix)]
fn restrict_dir(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut perms = std::fs::metadata(path)?.permissions();
    perms.set_mode(0o700);
    std::fs::set_permissions(path, perms)
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deterministic_test_root_layout() {
        let p = AppPaths::with_root("/tmp/duocast-test");
        assert_eq!(p.config_file(), Path::new("/tmp/duocast-test/config.toml"));
        assert_eq!(p.database_file(), Path::new("/tmp/duocast-test/duocast.db"));
        assert_eq!(p.logs_dir(), Path::new("/tmp/duocast-test/logs"));
        assert_eq!(p.recordings_dir, Path::new("/tmp/duocast-test/recordings"));
        assert_eq!(
            p.lock_file("host"),
            Path::new("/tmp/duocast-test/instance-host.lock")
        );
    }

    #[test]
    fn discovers_platform_specific_config_dir() {
        let p = AppPaths::for_env(
            Some("C:/Users/test/AppData/Roaming".into()),
            Some("/home/test/.config".into()),
            Some(PathBuf::from("/home/test")),
        );
        #[cfg(target_os = "windows")]
        assert!(p.config_dir.ends_with("DuoCast"));
        #[cfg(target_os = "macos")]
        assert!(p.config_dir.ends_with("Application Support/DuoCast"));
        #[cfg(all(unix, not(target_os = "macos")))]
        assert!(p.config_dir.ends_with("duocast"));
    }
}
