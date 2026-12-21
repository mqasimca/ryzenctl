//! Layouts are data. Only explicitly matched board and firmware pairs may
//! select an efivarfs path. Never guess a layout from a similar board name.
use super::Error;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Profile {
    pub board: String,
    pub versions: Vec<String>,
    pub blocks: BTreeMap<String, Block>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Block {
    pub structure: Option<String>,
    pub guid: String,
    pub size: usize,
    #[serde(default)]
    pub fields: Vec<Field>,
    pub curve: Option<Curve>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Field {
    pub section: Section,
    pub label: String,
    pub offset: usize,
    pub width: usize,
    pub labels: Option<BTreeMap<u32, String>>,
    pub divisor: Option<u32>,
    #[serde(default)]
    pub auto_zero: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Curve {
    pub mode_offset: usize,
    pub per_core: u8,
    pub sign_offset: usize,
    pub magnitude_offset: usize,
    pub capacity: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
/// A group of stored firmware settings.
pub enum Section {
    /// Base clock and Curve Optimizer mode.
    Cpu,
    /// Precision Boost Overdrive selectors.
    Pbo,
    /// Signed per-core Curve Optimizer offsets.
    Curve,
    /// Memory timings, voltages and clock selectors.
    Memory,
    /// Fan header profile selections.
    Fans,
    /// Peripheral and controller settings.
    Devices,
    /// Boot options exposed by the layout.
    Boot,
}

fn valid_guid(guid: &str) -> bool {
    guid.len() == 36
        && guid.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

impl Profile {
    fn validate(&self) -> Result<(), Error> {
        let mut labels = BTreeSet::new();
        let mut has_curve = false;
        if self.board.trim().is_empty()
            || self.board.contains(char::is_control)
            || self.blocks.is_empty()
            || self.versions.is_empty()
        {
            return Err(Error::Invalid("empty profile"));
        }
        for (name, b) in &self.blocks {
            if name.is_empty()
                || name.eq_ignore_ascii_case("AMITSESetup")
                || b.structure.as_deref().is_some_and(|s| {
                    !super::catalog::identifier(s) || s.eq_ignore_ascii_case("AMITSESETUP")
                })
                || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                || !valid_guid(&b.guid)
                || !(1..=1048576).contains(&b.size)
            {
                return Err(Error::Invalid("invalid block identifier or size"));
            }
            let fits = |offset: usize, width: usize| {
                offset.checked_add(width).is_some_and(|end| end <= b.size)
            };
            for f in &b.fields {
                if f.label.trim().is_empty()
                    || f.label.contains(char::is_control)
                    || f.section == Section::Curve
                    || !labels.insert((f.section, &f.label))
                    || !matches!(f.width, 1 | 2 | 4)
                    || !fits(f.offset, f.width)
                    || f.labels.as_ref().is_some_and(|map| {
                        map.is_empty()
                            || map.iter().any(|(code, label)| {
                                u64::from(*code) >= (1_u64 << (8 * f.width))
                                    || label.trim().is_empty()
                                    || label.contains(char::is_control)
                            })
                    })
                    || f.divisor == Some(0)
                    || [f.labels.is_some(), f.divisor.is_some(), f.auto_zero]
                        .into_iter()
                        .filter(|v| *v)
                        .count()
                        > 1
                {
                    return Err(Error::Invalid("invalid or duplicate field"));
                }
            }
            if let Some(c) = &b.curve {
                if has_curve
                    || !(1..=1024).contains(&c.capacity)
                    || !fits(c.mode_offset, 1)
                    || !fits(c.sign_offset, c.capacity)
                    || !fits(c.magnitude_offset, 2 * c.capacity)
                {
                    return Err(Error::Invalid("invalid curve layout"));
                }
                let signs = c.sign_offset..c.sign_offset + c.capacity;
                let magnitudes = c.magnitude_offset..c.magnitude_offset + 2 * c.capacity;
                if signs.contains(&c.mode_offset)
                    || magnitudes.contains(&c.mode_offset)
                    || (signs.start < magnitudes.end && magnitudes.start < signs.end)
                {
                    return Err(Error::Invalid("overlapping curve fields"));
                }
                has_curve = true;
            }
        }
        Ok(())
    }
}

pub(super) fn validated(json: &str) -> Result<Vec<Profile>, Error> {
    let catalog: Vec<Profile> = serde_json::from_str(json)?;
    let mut pairs = BTreeSet::new();
    let mut structures = BTreeMap::new();
    for profile in &catalog {
        profile.validate()?;
        // Offline CMO matching uses only the structure name across all boards.
        for (name, block) in &profile.blocks {
            if let Some(structure) = &block.structure
                && let Some(prev) = structures.insert(structure, name)
                && prev != name
            {
                return Err(Error::Invalid("ambiguous CMO structure mapping"));
            }
        }
        for v in &profile.versions {
            if v.trim().is_empty()
                || v.contains(char::is_control)
                || !pairs.insert((&profile.board, v))
            {
                return Err(Error::Invalid("empty or ambiguous firmware match"));
            }
        }
    }
    if catalog.is_empty() {
        return Err(Error::Invalid("empty catalog"));
    }
    Ok(catalog)
}
pub(super) fn select(json: &str, board: &str, version: &str) -> Result<Profile, Error> {
    validated(json)?
        .into_iter()
        .find(|p| p.board == board && p.versions.iter().any(|v| v == version))
        .ok_or_else(|| Error::Unsupported {
            board: board.into(),
            bios: version.into(),
        })
}
