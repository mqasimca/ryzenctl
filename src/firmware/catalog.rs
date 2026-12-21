//! Offline profile tools. CMO files provide declarations, never runtime paths.
use super::{
    CATALOG, Error,
    profile::{self, Profile},
    read_error,
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs::File, io::Read, path::Path};

fn bounded(path: &Path) -> Result<Vec<u8>, Error> {
    let mut data = Vec::new();
    File::open(path)
        .map_err(read_error(path))?
        .take(4_194_305)
        .read_to_end(&mut data)
        .map_err(read_error(path))?;
    if data.len() > 4_194_304 {
        return Err(Error::Invalid("input exceeds 4 MiB"));
    }
    Ok(data)
}

/// Validate and summarize the embedded catalog, a supplied catalog or a generated offline layout.
pub fn list(path: Option<&Path>) -> Result<Value, Error> {
    let input = path.map(bounded).transpose()?;
    let data = input
        .as_deref()
        .map(std::str::from_utf8)
        .transpose()
        .map_err(|_| Error::Invalid("expected UTF-8 JSON"))?
        .unwrap_or(CATALOG);
    if data.trim_start().starts_with('{') {
        return check_layout(serde_json::from_str(data)?);
    }
    let profiles: Vec<Profile> = profile::validated(data)?;
    Ok(Value::Array(
        profiles
            .iter()
            .map(|p| {
                json!({"board":p.board,"versions":p.versions,"blocks":p.blocks.len(),
 "fields":p.blocks.values().map(|b|b.fields.len()).sum::<usize>()})
            })
            .collect(),
    ))
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Member {
    offset: usize,
    width: usize,
    count: usize,
}
type Members = BTreeMap<String, Member>;
pub(super) fn identifier(s: &str) -> bool {
    !s.is_empty() && s.len() <= 160 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

#[derive(serde::Deserialize)]
struct Layout {
    kind: String,
    board_label: String,
    blocks: BTreeMap<String, LayoutBlock>,
}
#[derive(serde::Deserialize)]
struct LayoutBlock {
    bytes: usize,
    structure: String,
    field_count: usize,
    fields: Members,
}

fn check_layout(layout: Layout) -> Result<Value, Error> {
    let catalog = profile::validated(CATALOG)?;
    if layout.kind != "offline_layout"
        || layout.board_label.trim().is_empty()
        || layout.board_label.contains(char::is_control)
        || layout.blocks.is_empty()
    {
        return Err(Error::Invalid("expected a generated offline layout"));
    }
    let mut total = 0;
    for (key, block) in &layout.blocks {
        if block.fields.len() != block.field_count
            || block.fields.is_empty()
            || !catalog.iter().any(|p| {
                p.blocks
                    .get(key)
                    .is_some_and(|b| b.structure.as_ref() == Some(&block.structure))
            })
        {
            return Err(Error::Invalid(
                "unrecognized structure or inconsistent field count",
            ));
        }
        let mut ordered: Vec<_> = block.fields.iter().collect();
        ordered.sort_by_key(|(_, m)| m.offset);
        let mut offset = 0;
        for (name, m) in ordered {
            if !identifier(name) || m.offset != offset || m.width == 0 || m.count == 0 {
                return Err(Error::Invalid("invalid field boundaries"));
            }
            offset = m
                .width
                .checked_mul(m.count)
                .and_then(|size| offset.checked_add(size))
                .filter(|n| *n <= 4_194_304)
                .ok_or(Error::Invalid("field exceeds size limit"))?;
            total += 1;
        }
        if offset != block.bytes {
            return Err(Error::Invalid("structure length mismatch"));
        }
    }
    Ok(
        json!({"board_label":layout.board_label,"kind":layout.kind,"blocks":layout.blocks.len(),"fields":total}),
    )
}

type Declarations = BTreeMap<String, (usize, Members)>;

fn declarations(text: &str) -> Result<Declarations, Error> {
    let mut definitions = BTreeMap::new();
    let mut layouts = BTreeMap::new();
    for part in text.split("typedef struct {").skip(1) {
        let Some((body, tail)) = part.split_once('}') else {
            continue;
        };
        let Some((name, _)) = tail.split_once(';') else {
            continue;
        };
        let name = name.trim();
        if !identifier(name) {
            continue;
        }
        // Some exports repeat an identical typedef. A different body makes
        // both this type and any structures using its size ambiguous.
        if let Some(previous) = definitions.insert(name, body.trim()) {
            if previous != body.trim() {
                return Err(Error::Invalid("conflicting CMO type definitions"));
            }
            continue;
        }
        let mut offset = 0usize;
        let mut members = Members::new();
        let valid = body
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .all(|line| {
                let Some((ty, field)) = line
                    .strip_suffix(';')
                    .and_then(|decl| decl.split_once(char::is_whitespace))
                else {
                    return false;
                };
                let width = match ty {
                    "UINT8" | "INT8" | "CHAR8" => 1,
                    "UINT16" | "INT16" | "CHAR16" => 2,
                    "UINT32" | "INT32" => 4,
                    "UINT64" | "INT64" => 8,
                    _ => match layouts.get(ty) {
                        Some(&(size, _)) => size,
                        None => return false,
                    },
                };
                let (key, count) = match field.trim().split_once('[') {
                    Some((k, c)) => (
                        k,
                        c.strip_suffix(']')
                            .and_then(|s| s.parse::<usize>().ok())
                            .unwrap_or(0),
                    ),
                    None => (field.trim(), 1),
                };
                if !identifier(key)
                    || width == 0
                    || count == 0
                    || count > 4_194_304 / width
                    || offset + width * count > 4_194_304
                {
                    return false;
                }
                if members
                    .insert(
                        key.to_owned(),
                        Member {
                            offset,
                            width,
                            count,
                        },
                    )
                    .is_some()
                {
                    return false;
                }
                offset += width * count;
                true
            });
        if valid && !members.is_empty() {
            layouts.insert(name.to_owned(), (offset, members));
        }
    }
    Ok(layouts)
}

/// Inspect an ASUS CMO export. Set `generate` to include packed member offsets, widths and counts. No firmware settings are applied.
pub fn cmo(path: &Path, generate: bool) -> Result<Value, Error> {
    let data = bounded(path)?;
    let header = data
        .first_chunk::<8>()
        .ok_or(Error::Invalid("short EFI header"))?;
    let size = |i: usize| {
        u32::from_le_bytes([header[i], header[i + 1], header[i + 2], header[i + 3]]) as usize
    };
    if size(0) != data.len() - 8 || !(72..=4_194_304).contains(&size(4)) {
        return Err(Error::Invalid("invalid EFI sizes"));
    }
    let raw = efi_compress::decompress(&data, efi_compress::Compression::EfiStandard)
        .map_err(|_| Error::Invalid("EFI decompression failed"))?;
    if !raw.starts_with(b"$ProfileData") || raw.len() != size(4) {
        return Err(Error::Invalid("unsupported CMO header"));
    }
    let board = String::from_utf8_lossy(&raw[15..48])
        .trim_end_matches('\0')
        .to_string();
    if board.is_empty() || board.chars().any(char::is_control) {
        return Err(Error::Invalid("invalid CMO board label"));
    }
    let body =
        std::str::from_utf8(&raw[72..]).map_err(|_| Error::Invalid("non-text CMO declarations"))?;
    let layouts = declarations(body)?;
    let catalog = profile::validated(CATALOG)?;
    let mut blocks = BTreeMap::new();
    for part in body.split("$ProfileData(").skip(1) {
        let (name, rest) = part
            .split_once(')')
            .ok_or(Error::Invalid("missing structure name"))?;
        let Some((key, _)) = catalog
            .iter()
            .flat_map(|p| &p.blocks)
            .find(|(_, b)| b.structure.as_deref() == Some(name))
        else {
            continue;
        };
        let (hex, _) = rest
            .split_once("$End")
            .ok_or(Error::Invalid("missing block terminator"))?;
        let (length, members) = layouts
            .get(name)
            .ok_or(Error::Invalid("unsupported structure definition"))?;
        let mut count = 0;
        for byte in hex.split_whitespace() {
            if byte.len() != 2 || !byte.bytes().all(|v| v.is_ascii_hexdigit()) {
                return Err(Error::Invalid("invalid block data"));
            }
            count += 1;
        }
        if *length != count {
            return Err(Error::Invalid("declared size differs from stored block"));
        }
        let mut row = json!({"structure":name,"bytes":length,"field_count":members.len()});
        if generate {
            row["fields"] = json!(members)
        }
        if blocks.insert(key, row).is_some() {
            return Err(Error::Invalid("duplicate CMO structure"));
        }
    }
    if blocks.is_empty() {
        return Err(Error::Invalid("no recognized structures"));
    }
    Ok(
        json!({"board_label":board,"blocks":blocks,"kind":if generate{"offline_layout"}else{"inspection"}}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn packed_types() -> Result<(), Error> {
        let d = declarations(
            "typedef struct {\n UINT16 A[3];\n} Child;\ntypedef struct {\n UINT8 X;\n Child items[2];\n} Parent;",
        )?;
        assert_eq!(d["Parent"].0, 13);
        assert_eq!(d["Parent"].1["items"].offset, 1);
        assert!(declarations("typedef struct {\n UNKNOWN X;\n} Bad;")?.is_empty());
        assert!(declarations("typedef struct { UINT8 X; UINT8 Y; } Bad;")?.is_empty());
        let a = "typedef struct { UINT8 X; } A;";
        assert_eq!(declarations(&a.repeat(2))?["A"].0, 1);
        assert!(declarations(&format!("{a}typedef struct {{ UINT16 Y; }} A;")).is_err());
        Ok(())
    }
}
