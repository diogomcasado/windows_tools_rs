//! Helpers shared by the tests.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::system;

/// An empty folder for one test, deleted at the end.
pub struct TestDir(pub PathBuf);

impl TestDir {
    pub fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("wt_{name}_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Creates a junction, which unlike a symlink needs no special rights.
pub fn junction(link: &Path, target: &Path) {
    let status = Command::new(system::program("cmd").unwrap())
        .args(["/c", "mklink", "/J"])
        .args([link, target])
        .stdout(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
}
