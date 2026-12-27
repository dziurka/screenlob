// SPDX-License-Identifier: GPL-3.0-only

//! Files with what the program has to remember.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

/// Where the file of that name is, or would be.
pub fn path(name: &str) -> Result<PathBuf> {
    let state = match std::env::var_os("XDG_STATE_HOME") {
        Some(state) => PathBuf::from(state),
        None => {
            let home = std::env::var_os("HOME").context("no home directory")?;
            PathBuf::from(home).join(".local/state")
        }
    };
    Ok(state.join(crate::ID).join(name))
}

/// Writes a file that only the user can read.
pub fn save(path: &Path, contents: &[u8]) -> Result<()> {
    std::fs::create_dir_all(path.parent().context("no parent")?)?;
    // Written aside first, so a crash cannot damage it.
    let new = path.with_extension("new");
    let _ = std::fs::remove_file(&new);
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&new)?
        .write_all(contents)?;
    Ok(std::fs::rename(new, path)?)
}
