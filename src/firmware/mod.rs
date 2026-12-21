//! Linux efivarfs reader. All filenames and sizes come from compiled profiles.
//! A baseline supplied for comparison can never select a firmware path.

pub mod catalog;
mod decode;
mod profile;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
};
use thiserror::Error;

pub use decode::{Settings, Value};
pub use profile::Section;
use profile::{Block, Profile};

const CATALOG: &str = include_str!("../../profiles/layouts.json");

#[derive(Debug, Error)]
/// Firmware discovery, layout, read and comparison errors.
pub enum Error {
    #[error("cannot read {path}: {source}")]
    /// The kernel or filesystem refused a read.
    Read {
        /// File that could not be read.
        path: PathBuf,
        /// Underlying operating system error.
        source: io::Error,
    },
    #[error("no verified layout for {board}, BIOS {bios}. Use status for Linux telemetry")]
    /// No catalog entry matched the detected board and BIOS version.
    Unsupported {
        /// Detected DMI board name.
        board: String,
        /// Detected firmware version.
        bios: String,
    },
    #[error("invalid profile catalog: {0}")]
    /// The profile catalog could not be deserialized.
    Schema(#[from] serde_json::Error),
    #[error("invalid firmware layout: {0}")]
    /// A layout failed structural validation.
    Invalid(&'static str),
    #[error("cannot establish a single-package physical core count within the profile capacity")]
    /// A safe per-core count could not be determined.
    Topology,
    #[error("requested section is unavailable on this firmware")]
    /// The selected layout has no fields for this section.
    MissingSection,
    #[error("{name}: expected {expected} payload bytes, found {actual}")]
    /// A variable payload has an unexpected size.
    Size {
        /// Name of the EFI variable.
        name: String,
        /// Required payload length in bytes.
        expected: usize,
        /// Observed payload bytes after removing the attribute prefix, bounded at expected plus one.
        actual: usize,
    },
    #[error("baseline identity, block names or SHA-256 digests do not match the required format")]
    /// The baseline identity, block names or digest format are incompatible.
    Baseline,
}

fn read_error(path: &Path) -> impl FnOnce(io::Error) -> Error + '_ {
    |source| Error::Read {
        path: path.to_owned(),
        source,
    }
}

fn text(path: &Path) -> Result<String, Error> {
    fs::read_to_string(path)
        .map(|v| v.trim().to_owned())
        .map_err(read_error(path))
}

fn physical_cores(cpuinfo: &str) -> Option<usize> {
    let mut packages = std::collections::BTreeSet::new();
    let mut counts = std::collections::BTreeSet::new();
    for (key, value) in cpuinfo.lines().filter_map(|line| line.split_once(':')) {
        match key.trim() {
            "physical id" => {
                packages.insert(value.trim());
            }
            "cpu cores" => {
                counts.insert(value.trim().parse::<usize>().ok()?);
            }
            _ => {}
        }
    }
    if packages.len() != 1 || counts.len() != 1 {
        return None;
    }
    counts.first().copied()
}

fn payload(reader: impl Read, name: &str, size: usize, path: &Path) -> Result<Vec<u8>, Error> {
    let mut bytes = Vec::with_capacity(size + 5);
    reader
        .take((size + 5) as u64)
        .read_to_end(&mut bytes)
        .map_err(read_error(path))?;
    if bytes.len() != size + 4 {
        return Err(Error::Size {
            name: name.into(),
            expected: size,
            actual: bytes.len().saturating_sub(4),
        });
    }
    Ok(bytes.split_off(4))
}

fn read_block(name: &str, block: &Block) -> Result<Vec<u8>, Error> {
    let path = Path::new("/sys/firmware/efi/efivars").join(format!("{name}-{}", block.guid));
    payload(
        File::open(&path).map_err(read_error(&path))?,
        name,
        block.size,
        &path,
    )
}

/// Local identity and catalog coverage. Discovery never reads EFI variables.
#[derive(Debug, Serialize)]
pub struct Identification {
    /// DMI motherboard name.
    pub board: String,
    /// DMI firmware version.
    pub bios: String,
    /// Physical core count for a single package when identifiable.
    pub physical_cores: Option<usize>,
    /// Whether the compiled catalog matches this board and version.
    pub layout_available: bool,
}

fn identity() -> Result<(String, String), Error> {
    Ok((
        text(Path::new("/sys/class/dmi/id/board_name"))?,
        text(Path::new("/sys/class/dmi/id/bios_version"))?,
    ))
}

/// Inspect DMI and CPU topology without reading any EFI variable.
pub fn identify() -> Result<Identification, Error> {
    let (board, bios) = identity()?;
    let layout_available = match profile::select(CATALOG, &board, &bios) {
        Ok(_) => true,
        Err(Error::Unsupported { .. }) => false,
        Err(error) => return Err(error),
    };
    let physical_cores = physical_cores(&text(Path::new("/proc/cpuinfo"))?);
    Ok(Identification {
        board,
        bios,
        physical_cores,
        layout_available,
    })
}

/// A firmware reader bound to the layout selected for this host.
pub struct Firmware {
    profile: Profile,
    version: String,
}

impl Firmware {
    /// Select a verified layout from the detected board and BIOS version.
    pub fn detect() -> Result<Self, Error> {
        let (board, version) = identity()?;
        let profile = profile::select(CATALOG, &board, &version)?;
        Ok(Self { profile, version })
    }

    /// Read the requested section, or all supported sections when omitted.
    pub fn settings(&self, section: Option<Section>) -> Result<Settings, Error> {
        let cores = if section.is_none_or(|s| s == Section::Curve) {
            physical_cores(&text(Path::new("/proc/cpuinfo"))?)
        } else {
            None
        };
        decode::decode(&self.profile, &self.version, cores, section, read_block)
    }

    /// Fingerprint the selected profile’s payloads without exposing their contents.
    pub fn baseline(&self) -> Result<Baseline, Error> {
        let mut blocks = BTreeMap::new();
        for (name, block) in &self.profile.blocks {
            let digest = Sha256::digest(read_block(name, block)?);
            let sha256 = digest.iter().map(|b| format!("{b:02x}")).collect();
            blocks.insert(name.clone(), Fingerprint { sha256 });
        }
        Ok(Baseline {
            board: self.profile.board.clone(),
            version: self.version.clone(),
            blocks,
        })
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct Fingerprint {
    sha256: String,
}

/// Compatible with the original investigation manifest. Extra metadata is ignored.
#[derive(Debug, Serialize, Deserialize)]
pub struct Baseline {
    board: String,
    version: String,
    blocks: BTreeMap<String, Fingerprint>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
/// Outcome of comparing one stored configuration block.
pub enum Comparison {
    /// The two payload fingerprints agree.
    Match,
    /// The two payload fingerprints differ.
    Changed,
}

impl Baseline {
    /// Validate external names and hashes before comparing. Never accept paths from JSON.
    pub fn compare(&self, reference: &Self) -> Result<BTreeMap<String, Comparison>, Error> {
        if self.board != reference.board
            || self.version != reference.version
            || self.blocks.is_empty()
            || self.blocks.keys().ne(reference.blocks.keys())
        {
            return Err(Error::Baseline);
        }
        let mut result = BTreeMap::new();
        for (key, value) in &self.blocks {
            let other = &reference.blocks[key];
            for f in [value, other] {
                if f.sha256.len() != 64 || !f.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(Error::Baseline);
                }
            }
            let equal = value.sha256.eq_ignore_ascii_case(&other.sha256);
            result.insert(
                key.clone(),
                if equal {
                    Comparison::Match
                } else {
                    Comparison::Changed
                },
            );
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests;
