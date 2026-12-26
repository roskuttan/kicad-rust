//! MicroPython for processors that can run it: loaded once from its own site, and kept. It isn't part of
//! this program, as nobody needs all of its builds.

use crate::{outside, own_folder};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Error, ErrorKind, Result};
use std::path::PathBuf;

/// A build that was tried on simulated boards.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Python {
    /// The processor that it is for, as [`crate::facts`] and others call it.
    pub chip: &'static str,
    pub version: &'static str,
    /// Where it lies, and how many bytes it has.
    pub address: &'static str,
    pub size: usize,
    sha256: &'static str,
}

const ALL: [Python; 1] = [Python {
    chip: "ESP32-C6",
    version: "1.29.0",
    address: "https://micropython.org/resources/firmware/ESP32_GENERIC_C6-20260824-v1.29.0.bin",
    size: 1_967_664,
    sha256: "3688ba4e2c3949e639f5772e99fdb0efa1258b162a496133f78c108434195c89",
}];

impl Python {
    pub fn of(chip: &str) -> Option<&'static Python> {
        ALL.iter().find(|p| p.chip == chip)
    }

    /// The file on this computer, whether it is there or not.
    pub fn file(&self) -> Option<PathBuf> {
        let name = format!("MicroPython-{}-{}.bin", self.version, self.chip);
        Some(own_folder()?.parent()?.join("python").join(name))
    }

    /// Whether it was loaded before. Quick, without a look into the file.
    pub fn kept_here(&self) -> bool {
        self.file().is_some_and(|f| f.metadata().is_ok_and(|m| m.len() == self.size as u64))
    }

    fn is_right(&self, bytes: &[u8]) -> bool {
        let sum: String = Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect();
        sum == self.sha256
    }

    /// The build, if it was loaded before.
    pub fn kept(&self) -> Option<Vec<u8>> {
        fs::read(self.file()?).ok().filter(|b| self.is_right(b))
    }

    /// Loads it from its site unless it was loaded before. It is only taken if it is the one that was tried.
    pub fn fetch(&self) -> Result<Vec<u8>> {
        if let Some(bytes) = self.kept() {
            return Ok(bytes);
        }
        let bytes = outside::read(self.address, 0, self.size + 1)?;
        if !self.is_right(&bytes) {
            let why = "MicroPython didn't arrive as it should. Try again.";
            return Err(Error::new(ErrorKind::InvalidData, why));
        }
        if let Some(file) = self.file() {
            // Without a place to keep it, it is loaded again next time.
            let folder = file.parent().map_or(Ok(()), fs::create_dir_all);
            drop(folder.and_then(|()| outside::keep(&file, &bytes)));
        }
        Ok(bytes)
    }
}
