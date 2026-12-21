//! Best-effort Linux sensor readings, independent of the BIOS profile.
use serde::Serialize;
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[derive(Debug, Serialize)]
/// A best-effort Linux sensor and power-policy sample.
pub struct Snapshot {
    /// DMI motherboard name.
    pub board: Option<String>,
    /// DMI firmware version.
    pub bios: Option<String>,
    /// Current driver preference for X3D scheduling.
    pub x3d_preference: Option<String>,
    /// Active CPU frequency scaling driver on CPU 0.
    pub cpu0_driver: Option<String>,
    /// Scaling governor selected for CPU 0.
    pub cpu0_governor: Option<String>,
    /// Energy performance preference on CPU 0.
    pub cpu0_epp: Option<String>,
    /// Whether the CPU 0 policy permits boost.
    pub boost: Option<bool>,
    /// Temperature samples in degrees Celsius keyed by device and sensor label.
    pub temperatures_c: BTreeMap<String, f64>,
    /// Average package power in watts over roughly 250 ms.
    pub package_w: Option<f64>,
    /// SMU memory clocks or the reason they are unavailable.
    pub memory_clocks: MemoryClocks,
}

#[derive(Debug, Serialize, PartialEq)]
#[serde(tag = "status", rename_all = "snake_case")]
/// Status of the optional SMU memory-clock decoder.
pub enum MemoryClocks {
    /// The SMU table interface is absent.
    Unavailable,
    /// The current process cannot read the table.
    PermissionDenied,
    /// The table is unreadable, malformed or contains implausible clocks.
    Invalid,
    /// The reported table version has no decoder.
    Unsupported {
        /// SMU table version in hexadecimal.
        version: String,
    },
    /// Tentative readings from a recognized table layout.
    Experimental {
        /// Infinity Fabric frequency in MHz.
        fclk_mhz: f32,
        /// Memory controller frequency in MHz.
        uclk_mhz: f32,
        /// DRAM clock frequency in MHz, before double data rate conversion.
        mclk_mhz: f32,
    },
}

pub(crate) fn text(path: impl AsRef<Path>) -> Option<String> {
    Some(fs::read_to_string(path).ok()?.trim().to_owned())
}

pub(crate) fn paths(root: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(root)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|item| item.path())
}

pub(crate) fn temperatures(root: &Path) -> BTreeMap<String, f64> {
    let mut result = BTreeMap::new();
    for device in paths(root) {
        if !matches!(
            text(device.join("name")).as_deref(),
            Some("spd5118" | "k10temp")
        ) {
            continue;
        }
        for sensor in paths(&device) {
            let Some(stem) = sensor
                .file_name()
                .and_then(|f| f.to_str())
                .and_then(|f| f.strip_suffix("_input"))
                .filter(|s| s.starts_with("temp"))
            else {
                continue;
            };
            let Some(raw) = text(&sensor).and_then(|v| v.parse::<i32>().ok()) else {
                continue;
            };
            let label =
                text(device.join(format!("{stem}_label"))).unwrap_or_else(|| stem.to_owned());
            let id = device
                .join("device")
                .canonicalize()
                .unwrap_or_else(|_| device.clone());
            let key = format!(
                "{} {label}",
                id.file_name().unwrap_or_default().to_string_lossy()
            );
            result.insert(key, f64::from(raw) / 1000.);
        }
    }
    result
}

pub(crate) fn package_energy(zone: &Path) -> io::Result<u64> {
    fs::read_to_string(zone.join("energy_uj"))?
        .trim()
        .parse()
        .map_err(|_| io::Error::from(io::ErrorKind::InvalidData))
}

pub(crate) fn joules(before: u64, after: u64, range: Option<u64>) -> Option<f64> {
    if range.is_some_and(|max| max == 0 || before > max || after > max) {
        return None;
    }
    let delta = after
        .checked_sub(before)
        .or_else(|| range?.checked_sub(before)?.checked_add(after))?;
    Some(delta as f64 / 1e6)
}

pub(crate) fn package_power(zone: &Path) -> Option<f64> {
    if text(zone.join("name"))?.as_str() != "package-0" {
        return None;
    }
    let before = package_energy(zone).ok()?;
    let start = Instant::now();
    std::thread::sleep(Duration::from_millis(250));
    let after = package_energy(zone).ok()?;
    let elapsed = start.elapsed().as_secs_f64();
    let range = crate::cpu::number(zone.join("max_energy_range_uj"));
    Some((joules(before, after, range)? / elapsed * 10.).round() / 10.)
}

// Granite Ridge only. Indices from TuxTimings PM_TABLE_INDICES.md.
fn decode_table(bytes: &[u8]) -> MemoryClocks {
    if bytes.len() != 613 * 4 {
        return MemoryClocks::Invalid;
    }
    let sample = |index: usize| {
        let offset = index * 4;
        f32::from_le_bytes([
            bytes[offset],
            bytes[offset + 1],
            bytes[offset + 2],
            bytes[offset + 3],
        ])
    };
    let [fclk_mhz, uclk_mhz, mclk_mhz] = [71, 75, 79].map(sample);
    if [fclk_mhz, uclk_mhz, mclk_mhz]
        .iter()
        .all(|v| (1.0..10000.).contains(v))
    {
        MemoryClocks::Experimental {
            fclk_mhz,
            uclk_mhz,
            mclk_mhz,
        }
    } else {
        MemoryClocks::Invalid
    }
}

fn table(root: &Path) -> io::Result<Result<Vec<u8>, MemoryClocks>> {
    let Ok(version) = <[u8; 4]>::try_from(fs::read(root.join("pm_table_version"))?) else {
        return Ok(Err(MemoryClocks::Invalid));
    };
    let v = u32::from_le_bytes(version);
    if v != 0x00620205 {
        return Ok(Err(MemoryClocks::Unsupported {
            version: format!("{v:#010x}"),
        }));
    }
    Ok(Ok(fs::read(root.join("pm_table"))?))
}

impl Snapshot {
    /// CPU control temperature in Celsius, excluding DIMM sensors.
    pub fn control_temperature(&self) -> Option<f64> {
        self.temperatures_c
            .iter()
            .find(|(key, _)| key.ends_with(" Tctl"))
            .map(|(_, t)| *t)
    }
}

/// Missing sensors remain absent. No firmware variables are accessed.
pub fn snapshot() -> Snapshot {
    let root = Path::new("/sys");
    let policy = root.join("devices/system/cpu/cpu0/cpufreq");
    Snapshot {
        board: text(root.join("class/dmi/id/board_name")),
        bios: text(root.join("class/dmi/id/bios_version")),
        x3d_preference: x3d_preference(),
        cpu0_driver: text(policy.join("scaling_driver")),
        cpu0_governor: text(policy.join("scaling_governor")),
        cpu0_epp: text(policy.join("energy_performance_preference")),
        boost: match text(policy.join("boost")).as_deref() {
            Some("1") => Some(true),
            Some("0") => Some(false),
            _ => None,
        },
        temperatures_c: temperatures(&root.join("class/hwmon")),
        package_w: package_power(&root.join("class/powercap/intel-rapl:0")),
        memory_clocks: memory_clocks(),
    }
}

fn read_table() -> Result<Vec<u8>, MemoryClocks> {
    table(Path::new("/sys/kernel/ryzen_smu_drv")).unwrap_or_else(|e| {
        Err(match e.kind() {
            io::ErrorKind::NotFound => MemoryClocks::Unavailable,
            io::ErrorKind::PermissionDenied => MemoryClocks::PermissionDenied,
            _ => MemoryClocks::Invalid,
        })
    })
}

/// Read memory clocks from the optional Linux SMU interface.
pub fn memory_clocks() -> MemoryClocks {
    match read_table() {
        Ok(bytes) => decode_table(&bytes),
        Err(state) => state,
    }
}

fn extended(bytes: &[u8]) -> serde_json::Value {
    let sample = decode_table(bytes);
    let mut result = serde_json::json!(sample);
    if let MemoryClocks::Experimental {
        mclk_mhz, uclk_mhz, ..
    } = sample
    {
        result["uclk_to_mclk"] = serde_json::json!(uclk_mhz / mclk_mhz);
        result["table_version"] = serde_json::json!("0x00620205");
        for (name, i, max) in [
            ("ppt_w", 3, 2000.),
            ("iod_hotspot_c", 11, 150.),
            ("vdd_misc_v", 58, 3.),
            ("vsoc_v", 83, 3.),
            ("socket_power_w", 220, 2000.),
            ("vddg_iod_v", 259, 3.),
            ("vddg_ccd_v", 261, 3.),
            ("vddp_v", 269, 3.),
            ("vcore_v", 271, 3.),
        ] {
            let p = i * 4;
            let v = f32::from_le_bytes([bytes[p], bytes[p + 1], bytes[p + 2], bytes[p + 3]]);
            if v > 0. && v < max {
                result[name] = serde_json::json!(v)
            }
        }
    }
    result
}

/// Report clock ratio and available experimental sensor readings, or an availability status.
pub fn smu() -> serde_json::Value {
    match read_table() {
        Ok(bytes) => extended(&bytes),
        Err(state) => serde_json::json!(state),
    }
}

pub(crate) fn x3d_preference() -> Option<String> {
    paths(Path::new("/sys/bus/platform/drivers/amd_x3d_vcache"))
        .find_map(|p| text(p.join("amd_x3d_mode")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_memory_clocks() {
        let mut buf = [0u8; 613 * 4];
        assert_eq!(decode_table(&buf[4..]), MemoryClocks::Invalid);
        for (i, f) in [(71, 2000f32), (75, 1500.), (79, 3000.)] {
            buf[i * 4..i * 4 + 4].copy_from_slice(&f.to_le_bytes());
        }
        assert_eq!(
            decode_table(&buf),
            MemoryClocks::Experimental {
                fclk_mhz: 2000.,
                uclk_mhz: 1500.,
                mclk_mhz: 3000.
            }
        );
        buf[83 * 4..84 * 4].copy_from_slice(&1.25f32.to_le_bytes());
        let result = extended(&buf);
        assert_eq!(result["vsoc_v"], 1.25);
        assert_eq!(result["uclk_to_mclk"], 0.5);
        assert!(result.get("ppt_w").is_none());
        for invalid in [f32::NAN, f32::INFINITY, f32::MIN_POSITIVE, -1., 0., 10000.] {
            buf[284..288].copy_from_slice(&invalid.to_le_bytes());
            assert_eq!(decode_table(&buf), MemoryClocks::Invalid);
        }
    }
}
