//! Allows one desktop pet at a time.

use std::fs::{self, File, TryLockError};

use crate::{Result, partner};

/// `None` if another pet has it. The system releases it when the program ends.
pub fn claim() -> Result<Option<File>> {
    let folder = partner::folder()?;
    fs::create_dir_all(&folder)?;
    let file = File::create(folder.join("desktop.lock"))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e.into()),
    }
}
