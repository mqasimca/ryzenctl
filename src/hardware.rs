//! Read-only capability discovery and inventory. Whitelist DMI properties so
//! serial numbers and asset tags never enter the output.
use crate::{
    cpu, firmware,
    telemetry::{self, paths, text},
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::Path};

/// Report CPU, memory, kernel and motherboard identity.
pub fn info() -> Value {
    let topo = cpu::topology();
    json!({"cpu":cpu::identity(),"physical_cores":topo.physical_cores,"logical_cpus":topo.online_threads,
 "board_vendor":text("/sys/class/dmi/id/board_vendor"),"board":text("/sys/class/dmi/id/board_name"),
 "bios":text("/sys/class/dmi/id/bios_version"),"bios_date":text("/sys/class/dmi/id/bios_date"),
 "kernel":text("/proc/sys/kernel/osrelease"),"memory_kib":memtotal()})
}

fn memtotal() -> Option<u64> {
    text("/proc/meminfo")?.lines().find_map(|s| {
        s.strip_prefix("MemTotal:")?
            .split_whitespace()
            .next()?
            .parse()
            .ok()
    })
}

fn dimms(data: &str) -> BTreeMap<u16, BTreeMap<String, Value>> {
    let mut out = BTreeMap::<u16, BTreeMap<String, Value>>::new();
    for line in data.lines() {
        let Some((field, value)) = line
            .strip_prefix("E:MEMORY_DEVICE_")
            .and_then(|l| l.split_once('='))
        else {
            continue;
        };
        let Some((slot, key)) = field.split_once('_') else {
            continue;
        };
        let Ok(slot) = slot.parse() else { continue };
        let v = match key {
            "TYPE" | "FORM_FACTOR" | "LOCATOR" | "BANK_LOCATOR" | "PART_NUMBER"
            | "MANUFACTURER" => json!(value),
            "SIZE" | "RANK" | "SPEED_MTS" | "CONFIGURED_SPEED_MTS" | "DATA_WIDTH" => {
                json!(value.parse::<u64>().ok())
            }
            _ => continue,
        };
        out.entry(slot).or_default().insert(
            if key == "SIZE" {
                "size_bytes".to_owned()
            } else {
                key.to_lowercase()
            },
            v,
        );
    }
    out.retain(|_, m| {
        m.get("size_bytes")
            .and_then(Value::as_u64)
            .is_some_and(|s| s > 0)
    });
    out
}

/// Combine udev DIMM inventory, stored firmware settings and available sensor readings.
pub fn memory() -> Value {
    let modules = text("/run/udev/data/+dmi:id").map(|s| dimms(&s));
    let stored =
        firmware::Firmware::detect().and_then(|fw| fw.settings(Some(firmware::Section::Memory)));
    let temps: BTreeMap<_, _> = readings("temp")
        .into_iter()
        .filter(|(k, _)| k.starts_with("spd"))
        .collect();
    let smu = telemetry::smu();
    json!({"usable_kib":memtotal(),"smbios_modules":modules,"dimm_temperatures_c":temps,
 "stored_settings":stored.as_ref().ok().and_then(|s|s.sections.get(&firmware::Section::Memory)),
 "firmware_error":stored.as_ref().err().map(ToString::to_string),"live_clocks":smu})
}

// Restrict reads to numeric hwmon input files. Never touch controls or alarms.
const CHANNELS: [(&str, &str, f64); 5] = [
    ("temp", "temperatures_c", 1000.),
    ("fan", "fans_rpm", 1.),
    ("in", "volts", 1000.),
    ("curr", "amps", 1000.),
    ("power", "hwmon_w", 1e6),
];

fn channel(stem: &str) -> Option<(&'static str, &'static str, f64)> {
    CHANNELS.into_iter().find(|(prefix, _, _)| {
        stem.strip_prefix(prefix)
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    })
}

fn scan_hwmon(
    filter: Option<&str>,
    mut visit: impl FnMut(&str, String, Result<f64, &'static str>),
) {
    for dev in paths(Path::new("/sys/class/hwmon")) {
        let Some(name) = text(dev.join("name")) else {
            continue;
        };
        let id = dev
            .join("device")
            .canonicalize()
            .unwrap_or_else(|_| dev.clone());
        let id = id.file_name().unwrap_or_default().to_string_lossy();
        for p in paths(&dev) {
            let Some(stem) = p
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_suffix("_input"))
            else {
                continue;
            };
            let Some((prefix, group, scale)) = channel(stem) else {
                continue;
            };
            if filter.is_some_and(|f| f != prefix) {
                continue;
            }
            let value = fs::read_to_string(&p)
                .map_err(|e| match e.kind() {
                    std::io::ErrorKind::PermissionDenied => "permission_denied",
                    _ => "unavailable",
                })
                .and_then(|raw| {
                    raw.trim()
                        .parse::<i64>()
                        .map(|n| n as f64 / scale)
                        .map_err(|_| "invalid")
                });
            let label = text(dev.join(format!("{stem}_label"))).unwrap_or_else(|| stem.to_owned());
            visit(group, format!("{name} {id} {label}"), value);
        }
    }
}

fn readings(prefix: &str) -> BTreeMap<String, f64> {
    let mut result = BTreeMap::new();
    scan_hwmon(Some(prefix), |_, name, value| {
        if let Ok(v) = value {
            result.insert(name, v);
        }
    });
    result
}

/// Read all five supported hwmon input families and report unreadable channels separately.
pub fn sensors() -> Value {
    let mut report = json!({"source":"linux_hwmon","unavailable":{}});
    for (_, group, _) in CHANNELS {
        report[group] = json!({});
    }
    scan_hwmon(None, |group, name, value| match value {
        Ok(v) => report[group][name] = json!(v),
        Err(reason) => report["unavailable"][group][name] = json!(reason),
    });
    report
}

pub(crate) fn throttles() -> BTreeMap<String, u64> {
    let mut out = BTreeMap::new();
    for p in paths(Path::new("/sys/devices/system/cpu")) {
        for name in ["core_throttle_count", "package_throttle_count"] {
            if let Some(n) = cpu::number(p.join("thermal_throttle").join(name)) {
                out.insert(
                    format!(
                        "{} {name}",
                        p.file_name().unwrap_or_default().to_string_lossy()
                    ),
                    n,
                );
            }
        }
    }
    out
}

/// Read temperatures, fan speeds and any kernel throttle counters.
pub fn thermal() -> Value {
    json!({"temperatures_c":readings("temp"),"fans_rpm":readings("fan"),"thermal_throttle_counts":throttles()})
}
/// Report hwmon voltages and currents with optional SMU data.
pub fn voltage() -> Value {
    json!({"volts":readings("in"),"amps":readings("curr"),"smu":telemetry::smu()})
}
/// Sample package and physical-core power alongside hwmon and SMU readings.
pub fn power() -> Value {
    json!({"package_w":telemetry::package_power(Path::new("/sys/class/powercap/intel-rapl:0")),
 "core_w_by_siblings":cpu::core_power(),"hwmon_w":readings("power"),"smu":telemetry::smu()})
}

fn access(path: &str) -> String {
    match fs::File::open(path) {
        Ok(_) => "readable".into(),
        Err(e) => match e.kind() {
            std::io::ErrorKind::NotFound => "unavailable".into(),
            std::io::ErrorKind::PermissionDenied => "permission denied".into(),
            _ => e.to_string(),
        },
    }
}
/// Check sensor availability, permissions and firmware decoding without changing system state.
pub fn doctor() -> Value {
    let bios = firmware::Firmware::detect().and_then(|fw| fw.settings(None));
    let status = telemetry::snapshot();
    json!({"access":"read-only","amd_cpu":cpu::identity().vendor.as_deref()==Some("AuthenticAMD"),
 "cpu_driver":status.cpu0_driver,"cppc":access("/sys/devices/system/cpu/cpu0/acpi_cppc/highest_perf"),
 "x3d":status.x3d_preference,"cpu_sensors":status.control_temperature().is_some(),
 "smbios":access("/run/udev/data/+dmi:id"),"uefi":access("/sys/firmware/efi/efivars"),
 "firmware":bios.map_or_else(|e|e.to_string(),|_|"decoded".to_string()),
 "rapl":access("/sys/class/powercap/intel-rapl:0/energy_uj"),"msr":access("/dev/cpu/0/msr"),
 "smu":status.memory_clocks,"kernel_avg_freq":access("/sys/devices/system/cpu/cpu0/cpufreq/cpuinfo_avg_freq")})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_numbered_sensor_inputs() {
        assert_eq!(channel("power12"), Some(("power", "hwmon_w", 1e6)));
        assert_eq!(channel("in0"), Some(("in", "volts", 1000.)));
        for s in ["temp", "temp1_max", "fan1_enable", "pwm1", "in+1"] {
            assert!(channel(s).is_none());
        }
    }
    #[test]
    fn redact() {
        let slots = dimms(
            "E:MEMORY_DEVICE_1_SIZE=88\nE:MEMORY_DEVICE_1_SERIAL_NUMBER=secret\nE:MEMORY_DEVICE_0_SIZE=0",
        );
        assert_eq!(slots.len(), 1);
        assert_eq!(slots[&1].len(), 1);
    }
}
