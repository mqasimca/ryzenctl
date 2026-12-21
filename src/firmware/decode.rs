//! Interpret validated layouts independently of filesystem access.
use super::{
    Error,
    profile::{Block, Field, Profile, Section},
};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Debug, Serialize)]
#[serde(untagged)]
/// A stored scalar after decoding the profile’s encoding.
pub enum Value {
    /// A selector label or an explicit unknown code.
    Text(String),
    /// A numeric setting, including signed curve offsets.
    Number(i64),
    /// A numeric setting after division by the profile’s scale factor.
    Scaled(f64),
}

#[derive(Debug, Serialize)]
/// Supported UEFI settings decoded from one host.
pub struct Settings {
    #[serde(rename = "UEFI")]
    /// DMI board name and firmware version.
    pub identity: BTreeMap<&'static str, String>,
    #[serde(flatten)]
    /// Decoded fields grouped by section. Curve keys are physical core numbers.
    pub sections: BTreeMap<Section, BTreeMap<String, Value>>,
}

fn scalar(data: &[u8], field: &Field) -> Value {
    let mut bytes = [0; 4];
    bytes[..field.width].copy_from_slice(&data[field.offset..field.offset + field.width]);
    let raw = u32::from_le_bytes(bytes);
    if let Some(labels) = &field.labels {
        Value::Text(
            labels
                .get(&raw)
                .cloned()
                .unwrap_or_else(|| format!("unmapped code {raw}")),
        )
    } else if let Some(divisor) = field.divisor {
        Value::Scaled(f64::from(raw) / f64::from(divisor))
    } else if field.auto_zero && raw == 0 {
        Value::Text("Auto".into())
    } else {
        Value::Number(raw.into())
    }
}

pub(super) fn decode(
    profile: &Profile,
    version: &str,
    cores: Option<usize>,
    section: Option<Section>,
    mut read: impl FnMut(&str, &Block) -> Result<Vec<u8>, Error>,
) -> Result<Settings, Error> {
    let want = |s| section.is_none_or(|selected| selected == s);
    let mut result = Settings {
        identity: BTreeMap::from([
            ("Board", profile.board.clone()),
            ("BIOS", version.to_owned()),
        ]),
        sections: BTreeMap::new(),
    };
    for (name, block) in &profile.blocks {
        let curve = block.curve.as_ref().filter(|_| want(Section::Curve));
        if curve.is_none() && !block.fields.iter().any(|f| want(f.section)) {
            continue;
        }
        let data = read(name, block)?;
        if data.len() != block.size {
            return Err(Error::Size {
                name: name.clone(),
                expected: block.size,
                actual: data.len(),
            });
        }
        for f in block.fields.iter().filter(|f| want(f.section)) {
            result
                .sections
                .entry(f.section)
                .or_default()
                .insert(f.label.clone(), scalar(&data, f));
        }
        if let Some(c) = curve {
            let offsets = result.sections.entry(Section::Curve).or_default();
            if data[c.mode_offset] != c.per_core {
                continue;
            }
            let count = cores
                .filter(|n| (1..=c.capacity).contains(n))
                .ok_or(Error::Topology)?;
            for i in 0..count {
                let pos = c.magnitude_offset + 2 * i;
                let mag = i64::from(u16::from_le_bytes([data[pos], data[pos + 1]]));
                let value = match data[c.sign_offset + i] {
                    0 => Value::Number(mag),
                    1 => Value::Number(-mag),
                    other => Value::Text(format!("unmapped sign {other}")),
                };
                offsets.insert(i.to_string(), value);
            }
        }
    }
    if result.sections.is_empty() {
        return Err(Error::MissingSection);
    }
    Ok(result)
}
