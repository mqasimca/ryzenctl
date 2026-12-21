//! Passive CPU accounting across the same interval as the package energy sample.
use crate::{cpu, telemetry};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::Path,
    time::{Duration, Instant},
};

type Ticks = BTreeMap<u32, (u64, u64)>;

fn activity(before: &Ticks, after: &Ticks, ids: &BTreeSet<u32>) -> Option<f64> {
    if ids.is_empty() {
        return None;
    }
    // Require a complete window, including both siblings on SMT systems.
    ids.iter()
        .map(|id| cpu::busy(*before.get(id)?, *after.get(id)?).map(|pct| pct / 100.))
        .sum()
}

fn read_energy(zone: &Path) -> Result<u64, &'static str> {
    telemetry::package_energy(zone).map_err(|err| match err.kind() {
        io::ErrorKind::PermissionDenied => "permission_denied",
        io::ErrorKind::NotFound => "unavailable",
        _ => "read_error",
    })
}

fn report(energy: Result<f64, &str>, busy: Option<f64>, duration: Duration) -> Value {
    let seconds = duration.as_secs_f64();
    let joules = energy.ok();
    let watts = joules.filter(|_| seconds > 0.).map(|j| j / seconds);
    let busy_seconds = busy.map(|v| v * seconds);
    let ratio = busy_seconds
        .zip(joules)
        .filter(|(_, j)| *j > 0.)
        .map(|(b, j)| b / j);
    json!({
        "source":"linux_powercap","package":0,"interval_ms":duration.as_millis(),
        "energy_status":energy.err().unwrap_or("measured"),
        "energy_j":joules,"average_w":watts,"busy_thread_seconds":busy_seconds,
        "busy_thread_seconds_per_joule":ratio
    })
}

/// Estimate busy logical CPU time per joule on package zero without generating a workload.
pub fn efficiency() -> Value {
    let zone = Path::new("/sys/class/powercap/intel-rapl:0");
    let topo = cpu::topology();
    let ids = topo
        .cores
        .iter()
        .filter(|c| c.package == Some(0))
        .flat_map(|c| c.thread_ids())
        .collect::<BTreeSet<_>>();
    let read_ticks = || cpu::ticks(&telemetry::text("/proc/stat").unwrap_or_default());
    let range = cpu::number(zone.join("max_energy_range_uj"));
    let before = read_ticks();
    let first = if telemetry::text(zone.join("name")).as_deref() == Some("package-0") {
        read_energy(zone)
    } else {
        Err("unavailable")
    };
    let start = Instant::now();
    std::thread::sleep(Duration::from_millis(250));
    let energy = first
        .and_then(|a| telemetry::joules(a, read_energy(zone)?, range).ok_or("invalid_counter"));
    let elapsed = start.elapsed();
    let after = read_ticks();
    report(energy, activity(&before, &after, &ids), elapsed)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn energy_units_and_wrap() {
        assert_eq!(telemetry::joules(1_000_000, 3_000_000, None), Some(2.));
        assert_eq!(
            telemetry::joules(9_000_000, 1_000_000, Some(10_000_000)),
            Some(2.)
        );
        assert!(telemetry::joules(9, 1, None).is_none());
        assert!(telemetry::joules(11, 1, Some(10)).is_none());
        let out = report(Ok(2.), Some(1.5), Duration::from_millis(500));
        assert_eq!(out["average_w"], 4.);
        assert_eq!(out["busy_thread_seconds_per_joule"], 0.375);
    }

    #[test]
    fn incomplete_samples_do_not_produce_ratios() {
        for e in [Err("permission_denied"), Ok(0.)] {
            assert!(
                report(e, Some(1.), Duration::from_secs(1))["busy_thread_seconds_per_joule"]
                    .is_null()
            );
        }
        let before = Ticks::from([(0, (100, 0)), (1, (100, 1))]);
        let after = Ticks::from([(0, (200, 50)), (1, (200, 1))]);
        assert_eq!(
            activity(&before, &after, &BTreeSet::from([0, 1])),
            Some(1.5)
        );
        assert!(activity(&before, &after, &BTreeSet::from([0, 2])).is_none());
        assert!(activity(&before, &after, &BTreeSet::new()).is_none());
    }
}
