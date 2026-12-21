use super::mean;
use crate::cpu;
use serde_json::{Value, json};
use std::collections::BTreeMap;

const INTERVALS: usize = 5;
const REQUIRED: usize = 3;
const GAP_PCT: f64 = 5.;

#[derive(Default)]
struct Gaps {
    loaded: usize,
    active: Vec<f64>,
    effective: Vec<f64>,
    reported: Vec<f64>,
    gaps: Vec<f64>,
    valid_run: usize,
    longest_valid: usize,
    streak: usize,
    longest: usize,
}

impl Gaps {
    fn observe(&mut self, sample: Option<&cpu::Thread>) {
        if let Some(t) = sample.filter(|t| t.usage_pct.is_some_and(|load| load >= 95.)) {
            self.loaded += 1;
            self.reported.extend(t.scaling_mhz);
            self.active.extend(t.active_mhz);
            self.effective.extend(t.effective_mhz);
            if let Some(gap) = t.loaded_clock_gap_pct {
                self.valid_run += 1;
                self.longest_valid = self.longest_valid.max(self.valid_run);
                self.gaps.push(gap);
                if gap >= GAP_PCT {
                    self.streak += 1;
                    self.longest = self.longest.max(self.streak);
                    return;
                }
                self.streak = 0;
                return;
            }
        }
        self.valid_run = 0;
        self.streak = 0;
    }

    fn report(self) -> Value {
        let status = if self.longest >= REQUIRED {
            "persistent_gap"
        } else if self.loaded < REQUIRED {
            "insufficient_load"
        } else if self.gaps.len() < REQUIRED {
            "insufficient_counters"
        } else if self.longest_valid < REQUIRED {
            "interrupted_samples"
        } else {
            "no_persistent_gap_observed"
        };
        json!({"status":status,"loaded_samples":self.loaded,"valid_samples":self.gaps.len(),
            "longest_gap_run":self.longest,"mean_gap_pct":mean(self.gaps.into_iter()),
            "mean_scaling_mhz":mean(self.reported.into_iter()),"mean_active_mhz":mean(self.active.into_iter()),
            "mean_effective_mhz":mean(self.effective.into_iter())})
    }
}

/// Flag sustained loaded clock gaps over five passive intervals, without stressing the CPU.
pub fn stretching() -> Value {
    let mut records = BTreeMap::<u32, Gaps>::new();
    let mut active_readable = false;
    for _ in 0..INTERVALS {
        let threads = cpu::sample();
        for (&id, thread) in &threads {
            records.entry(id).or_default();
            active_readable |= thread.active_mhz.is_some();
        }
        for (id, gaps) in &mut records {
            gaps.observe(threads.get(id));
        }
    }
    let threads = records
        .into_iter()
        .map(|(id, g)| (id, g.report()))
        .collect::<BTreeMap<_, _>>();
    json!({"threads":threads,"samples":INTERVALS,"active_clock_observed":active_readable,
        "gap_threshold_pct":GAP_PCT,"required_consecutive":REQUIRED,"minimum_load_pct":95})
}

fn ratio(mhz: Option<f64>, watts: Option<f64>) -> Option<f64> {
    let w = watts.filter(|v| *v > 0.)?;
    Some((mhz? / w * 100.).round() / 100.)
}

fn descending(mut readings: Vec<(String, f64)>) -> Vec<String> {
    readings.sort_by(|a, b| b.1.total_cmp(&a.1));
    readings.into_iter().map(|(key, _)| key).collect()
}

/// Group sibling activity, preference and concurrent AMD energy readings by physical core.
pub fn cores() -> Value {
    let topo = cpu::topology();
    let (threads, watts) = cpu::sample_interval(true);
    let mut cores = BTreeMap::new();
    let mut loaded = Vec::new();
    let mut efficiency = Vec::new();
    for core in topo.cores {
        let siblings = core
            .thread_ids()
            .filter_map(|id| threads.get(&id))
            .collect::<Vec<_>>();
        let load = mean(siblings.iter().filter_map(|t| t.usage_pct));
        // SMT siblings share hardware. Adding both frequencies would double count cycles.
        let effective = siblings
            .iter()
            .filter_map(|t| t.effective_mhz)
            .reduce(f64::max);
        let active = siblings
            .iter()
            .filter(|t| t.usage_pct.is_some_and(|v| v >= 95.))
            .filter_map(|t| t.active_mhz)
            .reduce(f64::max);
        let power = watts.get(&core.threads).copied();
        let mhz_per_watt = ratio(effective, power);
        if let Some(mhz) = active {
            if let Some(value) = mhz_per_watt {
                efficiency.push((core.threads.clone(), value));
            }
            loaded.push((core.threads.clone(), mhz));
        }
        cores.insert(
            core.threads,
            json!({"core":core.core,"package":core.package,
            "preferred_rank":core.preferred_rank,"mean_load_pct":load,
            "peak_kernel_avg_mhz":siblings.iter().filter_map(|t|t.kernel_avg_mhz).reduce(f64::max),
            "peak_scaling_mhz": siblings.iter().filter_map(|t|t.scaling_mhz).reduce(f64::max),
            "peak_effective_mhz":effective,"loaded_active_mhz":active,"power_w":power,
            "effective_mhz_per_w":mhz_per_watt}),
        );
    }
    json!({"cores":cores,"highest_ranked_threads":topo.highest_ranked_threads,
        "loaded_clock_order":descending(loaded),"loaded_mhz_per_w_order":descending(efficiency)})
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(gap: Option<f64>) -> cpu::Thread {
        cpu::Thread {
            usage_pct: Some(100.),
            active_mhz: Some(4800.),
            effective_mhz: Some(4700.),
            scaling_mhz: Some(5100.),
            loaded_clock_gap_pct: gap,
            kernel_avg_mhz: None,
            max_mhz: None,
            preferred_rank: None,
            idle_pct: BTreeMap::new(),
        }
    }
    #[test]
    fn only_consecutive_loaded_gaps_trigger() {
        let mut g = Gaps::default();
        for gap in [Some(6.), Some(5.), None, Some(7.), Some(8.)] {
            g.observe(Some(&sample(gap)));
        }
        let report = g.report();
        assert_eq!(report["longest_gap_run"], 2);
        assert_eq!(report["status"], "interrupted_samples");
        let mut g = Gaps::default();
        for _ in 0..3 {
            g.observe(Some(&sample(Some(5.))));
        }
        assert_eq!(g.report()["status"], "persistent_gap");
        let mut g = Gaps::default();
        for _ in 0..5 {
            g.observe(Some(&sample(None)));
        }
        assert_eq!(g.report()["status"], "insufficient_counters");
        assert_eq!(Gaps::default().report()["status"], "insufficient_load");
    }
    #[test]
    fn efficiency_needs_both_counters() {
        assert_eq!(
            descending(vec![("0".into(), 100.), ("1".into(), 200.)]),
            ["1", "0"]
        );
        assert_eq!(ratio(None, Some(2.)), None);
        assert_eq!(ratio(Some(4000.), Some(0.)), None);
        assert_eq!(ratio(Some(4000.), Some(4.)), Some(1000.));
    }
}
