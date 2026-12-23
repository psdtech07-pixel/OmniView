//! OS-standard configuration, data, and cache directory resolution.

use std::fs;
use std::path::{Path, PathBuf};

use omniview_core::{AppError, ErrorCategory, Result};

const APP_DIR_NAME: &str = "omniview";

/// Resolved platform-appropriate directories for OmniView state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
}

impl AppPaths {
    /// Resolves OS-standard paths (XDG Base Directories on Linux, platform equivalents on Windows/macOS).
    pub fn discover() -> Result<Self> {
        let config_base = dirs::config_dir().ok_or_else(|| {
            AppError::new(
                ErrorCategory::Platform,
                "discover_paths",
                "unable to resolve configuration directory",
            )
        })?;
        let data_base = dirs::data_local_dir().ok_or_else(|| {
            AppError::new(
                ErrorCategory::Platform,
                "discover_paths",
                "unable to resolve local data directory",
            )
        })?;
        let cache_base = dirs::cache_dir().ok_or_else(|| {
            AppError::new(
                ErrorCategory::Platform,
                "discover_paths",
                "unable to resolve cache directory",
            )
        })?;

        Ok(Self::from_bases(&config_base, &data_base, &cache_base))
    }

    /// Constructs application paths relative to explicit base directories.
    pub fn from_bases(config_base: &Path, data_base: &Path, cache_base: &Path) -> Self {
        Self {
            config_dir: config_base.join(APP_DIR_NAME),
            data_dir: data_base.join(APP_DIR_NAME),
            cache_dir: cache_base.join(APP_DIR_NAME),
        }
    }

    /// Creates the config, data, and cache directories if they do not exist.
    pub fn ensure_dirs(&self) -> Result<()> {
        for dir in [&self.config_dir, &self.data_dir, &self.cache_dir] {
            fs::create_dir_all(dir).map_err(|err| {
                AppError::new(
                    ErrorCategory::Io,
                    "create_app_dir",
                    "failed to create application directory",
                )
                .with_next_step("Check directory permissions for your user account.")
                .with_source(err)
            })?;
        }
        Ok(())
    }

    /// Returns a short, privacy-safe platform name for display in diagnostics.
    pub const fn platform_name() -> &'static str {
        if cfg!(target_os = "linux") {
            "Linux"
        } else if cfg!(target_os = "windows") {
            "Windows"
        } else if cfg!(target_os = "macos") {
            "macOS"
        } else {
            "Unknown"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn appends_app_dir_to_base_directories() {
        let paths = AppPaths::from_bases(
            Path::new("/tmp/cfg"),
            Path::new("/tmp/data"),
            Path::new("/tmp/cache"),
        );
        assert_eq!(paths.config_dir, PathBuf::from("/tmp/cfg/omniview"));
        assert_eq!(paths.data_dir, PathBuf::from("/tmp/data/omniview"));
        assert_eq!(paths.cache_dir, PathBuf::from("/tmp/cache/omniview"));
    }

    #[test]
    fn ensures_and_cleans_up_directories() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let root = std::env::temp_dir().join(format!("omniview-platform-test-{stamp}"));
        let paths =
            AppPaths::from_bases(&root.join("cfg"), &root.join("data"), &root.join("cache"));

        paths.ensure_dirs().expect("create dirs");
        assert!(paths.config_dir.is_dir());
        assert!(paths.data_dir.is_dir());
        assert!(paths.cache_dir.is_dir());

        let _ = fs::remove_dir_all(&root);
    }
}
