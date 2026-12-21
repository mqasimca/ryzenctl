//! Passive diagnostics. No workloads, policy changes or writes to hardware.
mod clocks;
mod efficiency;
mod errors;
mod placement;
mod tuning;

pub use clocks::{cores, stretching};
pub use efficiency::efficiency;
pub use errors::{errors, offsets, stability};
pub use placement::x3d;
pub use tuning::{fabric, pbo, timings};

use crate::{cpu, hardware, telemetry};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path, time::Instant};

/// Counter history for one CLI invocation. Kernel counters are never cleared.
#[derive(Default)]
pub struct Throttling {
    previous: Option<(Instant, BTreeMap<String, u64>)>,
}

impl Throttling {
    /// Pair cumulative kernel counters with changes since the previous observation.
    pub fn sample(&mut self) -> Value {
        let counters = hardware::throttles();
        let temperatures = telemetry::temperatures(Path::new("/sys/class/hwmon"));
        let mut result = self.observe(counters);
        result["temperatures_c"] = json!(
            temperatures
                .into_iter()
                .filter(|(name, _)| name.contains(" Tctl") || name.contains(" Tccd"))
                .collect::<BTreeMap<_, _>>()
        );
        let loads = cpu::sample().into_values().filter_map(|t| t.usage_pct);
        result["mean_load_pct"] = json!(mean(loads));
        result
    }

    fn observe(&mut self, counters: BTreeMap<String, u64>) -> Value {
        let now = Instant::now();
        let mut rows = BTreeMap::new();
        for (key, count) in &counters {
            let previous = self.previous.as_ref().and_then(|(_, old)| old.get(key));
            let delta = previous.and_then(|n| count.checked_sub(*n));
            let status = match (previous, delta) {
                (None, _) => "baseline",
                (_, None) => "reset_or_wrap",
                (_, Some(0)) => "unchanged",
                _ => "increased",
            };
            rows.insert(key, json!({"total":count,"delta":delta,"status":status}));
        }
        let elapsed = self
            .previous
            .as_ref()
            .map(|(then, _)| now.duration_since(*then).as_millis());
        let result = json!({"available":!rows.is_empty(),"interval_ms":elapsed,"counters":rows});
        self.previous = Some((now, counters));
        result
    }
}

fn mean(values: impl Iterator<Item = f64>) -> Option<f64> {
    let (sum, n) = values.fold((0., 0u64), |(sum, n), x| (sum + x, n + 1));
    (n > 0).then(|| (sum * 100. / n as f64).round() / 100.)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resets_and_absences_break_counter_history() {
        let mut history = Throttling::default();
        let counter = |n| BTreeMap::from([("cpu0".into(), n)]);
        assert!(history.observe(counter(5))["counters"]["cpu0"]["delta"].is_null());
        assert_eq!(history.observe(counter(8))["counters"]["cpu0"]["delta"], 3);
        assert_eq!(
            history.observe(counter(1))["counters"]["cpu0"]["status"],
            "reset_or_wrap"
        );
        assert_eq!(history.observe(BTreeMap::new())["available"], false);
        assert!(history.observe(counter(10))["counters"]["cpu0"]["delta"].is_null());
    }
}
