#[cfg(unix)]
use std::os::unix::fs::DirBuilderExt;
use std::{fs, path::PathBuf};

/// A short canonical path leaves space for the Unix socket suffix on macOS.
pub struct Home(pub PathBuf);

impl Home {
    pub fn new() -> Self {
        let path = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("ic{:08x}", getrandom::u32().unwrap()));
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        builder.mode(0o700);
        builder.create(&path).unwrap();
        Self(path)
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}
