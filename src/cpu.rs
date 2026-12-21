//! Linux CPU topology, cumulative idle counters, and bounded activity samples.
use crate::telemetry::{paths, text};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    os::unix::fs::FileExt,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const ROOT: &str = "/sys/devices/system/cpu";

pub(crate) fn number(path: impl AsRef<Path>) -> Option<u64> {
    text(path)?.parse().ok()
}

#[derive(Debug, Serialize)]
/// Kernel CPU identity with an optional CPUID brand string.
pub struct Identity {
    /// Processor name from the first CPU record.
    pub name: Option<String>,
    /// Vendor identifier from Linux.
    pub vendor: Option<String>,
    /// Decimal CPU family reported by Linux.
    pub family: Option<String>,
    /// Processor model number within the family.
    pub model: Option<String>,
    /// Silicon stepping identifier.
    pub stepping: Option<String>,
    /// Loaded microcode revision.
    pub microcode: Option<String>,
    /// Instruction and capability flags exposed by the kernel.
    pub features: Vec<String>,
    /// Brand string read via CPUID on x86-64.
    pub cpuid_brand: Option<String>,
}

/// Read the first processor record and query CPUID where supported.
pub fn identity() -> Identity {
    let data = text("/proc/cpuinfo").unwrap_or_default();
    let field = |key: &str| {
        data.lines()
            .filter_map(|l| l.split_once(':'))
            .find(|(k, _)| k.trim() == key)
            .map(|(_, v)| v.trim().to_owned())
    };
    #[cfg(target_arch = "x86_64")]
    let cpuid_brand = raw_cpuid::CpuId::new()
        .get_processor_brand_string()
        .map(|b| b.as_str().trim().to_owned());
    #[cfg(not(target_arch = "x86_64"))]
    let cpuid_brand = None;
    Identity {
        name: field("model name"),
        vendor: field("vendor_id"),
        family: field("cpu family"),
        model: field("model"),
        stepping: field("stepping"),
        microcode: field("microcode"),
        features: field("flags")
            .unwrap_or_default()
            .split_whitespace()
            .map(str::to_owned)
            .collect(),
        cpuid_brand,
    }
}

#[derive(Debug, Serialize)]
/// One physical core represented by its logical siblings.
pub struct Core {
    /// Physical processor package ID.
    pub package: Option<u64>,
    /// Kernel die identifier, which can differ from a chiplet index.
    pub die: Option<u64>,
    /// Core identifier within the package.
    pub core: Option<u64>,
    /// Linux CPU list of SMT siblings.
    pub threads: String,
    /// Logical CPUs sharing this core’s L3 cache.
    pub l3_shared: Option<String>,
    /// Preferred-core ranking from AMD P-State or CPPC.
    pub preferred_rank: Option<u64>,
}
impl Core {
    /// Logical CPU IDs in the kernel sibling list, including ranges.
    pub fn thread_ids(&self) -> impl Iterator<Item = u32> + '_ {
        self.threads
            .split(',')
            .filter_map(|part| {
                let (lo, hi) = part.split_once('-').unwrap_or((part, part));
                Some(lo.parse::<u32>().ok()?..=hi.parse::<u32>().ok()?)
            })
            .flatten()
    }
}

#[derive(Debug, Serialize)]
/// Topology of cores with at least one online CPU.
pub struct Topology {
    /// L3 sharing lists mapped to cache size strings from sysfs.
    pub l3_domains: BTreeMap<String, String>,
    /// Number of online logical CPUs.
    pub online_threads: usize,
    /// Number of distinct sibling sets.
    pub physical_cores: usize,
    /// One record per detected sibling set.
    pub cores: Vec<Core>,
    /// Sibling lists tied for the highest available preference rank.
    pub highest_ranked_threads: Vec<String>,
}

fn online() -> BTreeMap<u32, PathBuf> {
    paths(Path::new(ROOT))
        .filter_map(|p| {
            let id = p
                .file_name()?
                .to_str()?
                .strip_prefix("cpu")?
                .parse::<u32>()
                .ok()?;
            (text(p.join("online")).as_deref() != Some("0")).then_some((id, p))
        })
        .collect()
}
fn rank(p: &Path) -> Option<u64> {
    number(p.join("cpufreq/amd_pstate_prefcore_ranking"))
        .or_else(|| number(p.join("acpi_cppc/highest_perf")))
}

/// Group online CPUs by SMT siblings and L3 sharing domains.
pub fn topology() -> Topology {
    let cpus = online();
    let mut seen = BTreeSet::new();
    let mut cores = Vec::new();
    let mut l3_domains = BTreeMap::new();
    for (id, p) in &cpus {
        let t = p.join("topology");
        let threads = text(t.join("thread_siblings_list")).unwrap_or_else(|| id.to_string());
        if !seen.insert(threads.clone()) {
            continue;
        }
        let l3_shared = paths(&p.join("cache"))
            .find(|c| number(c.join("level")) == Some(3))
            .and_then(|c| {
                let shared = text(c.join("shared_cpu_list"))?;
                if let Some(size) = text(c.join("size")) {
                    l3_domains.insert(shared.clone(), size);
                }
                Some(shared)
            });
        cores.push(Core {
            package: number(t.join("physical_package_id")),
            die: number(t.join("die_id")),
            core: number(t.join("core_id")),
            threads,
            l3_shared,
            preferred_rank: rank(p),
        });
    }
    let best = cores.iter().filter_map(|c| c.preferred_rank).max();
    let highest_ranked_threads = cores
        .iter()
        .filter(|c| best.is_some() && c.preferred_rank == best)
        .map(|c| c.threads.clone())
        .collect();
    Topology {
        l3_domains,
        online_threads: cpus.len(),
        physical_cores: cores.len(),
        cores,
        highest_ranked_threads,
    }
}

#[derive(Debug, Serialize)]
/// A cache instance shared by one or more logical CPUs.
pub struct Cache {
    /// Cache level, starting at one.
    pub level: u64,
    /// Kernel classification such as Data, Instruction or Unified.
    pub kind: String,
    /// Capacity with its sysfs unit suffix.
    pub size: String,
    /// Linux CPU list sharing this cache.
    pub shared_cpus: String,
    /// Coherency line size in bytes.
    pub line_bytes: Option<u64>,
    /// Set associativity reported by the kernel.
    pub ways: Option<u64>,
}
/// List distinct cache instances by level, kind and sharing list.
pub fn caches() -> Vec<Cache> {
    let mut seen = BTreeMap::new();
    for p in online().values() {
        for c in paths(&p.join("cache")) {
            let (Some(level), Some(kind), Some(size), Some(shared)) = (
                number(c.join("level")),
                text(c.join("type")),
                text(c.join("size")),
                text(c.join("shared_cpu_list")),
            ) else {
                continue;
            };
            seen.entry((level, kind.clone(), shared.clone()))
                .or_insert_with(|| Cache {
                    level,
                    kind,
                    size,
                    shared_cpus: shared,
                    line_bytes: number(c.join("coherency_line_size")),
                    ways: number(c.join("ways_of_associativity")),
                });
        }
    }
    seen.into_values().collect()
}

pub(crate) fn ticks(data: &str) -> BTreeMap<u32, (u64, u64)> {
    data.lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            let id = it.next()?.strip_prefix("cpu")?.parse().ok()?;
            // guest counters are already included in user and nice.
            let v = it
                .take(8)
                .map(str::parse::<u64>)
                .collect::<Result<Vec<_>, _>>()
                .ok()?;
            Some((
                id,
                (v.iter().sum(), v.get(3)? + v.get(4).copied().unwrap_or(0)),
            ))
        })
        .collect()
}

pub(crate) fn busy(a: (u64, u64), b: (u64, u64)) -> Option<f64> {
    let total = b.0.checked_sub(a.0)?;
    let active = total.checked_sub(b.1.checked_sub(a.1)?)?;
    (total > 0).then(|| (active as f64 * 1000. / total as f64).round() / 10.)
}

fn read_msr(cpu: u32, register: u64) -> Option<u64> {
    let mut bytes = [0; 8];
    // Only called with fixed counter addresses.
    let file = File::open(format!("/dev/cpu/{cpu}/msr")).ok()?;
    (file.read_at(&mut bytes, register).ok()? == 8).then(|| u64::from_le_bytes(bytes))
}
fn idle(p: &Path) -> BTreeMap<String, u64> {
    paths(&p.join("cpuidle"))
        .filter_map(|s| Some((text(s.join("name"))?, number(s.join("time"))?)))
        .collect()
}

// CPUIdle can charge an entire sleep interval when the CPU wakes, even
// if that interval began before our first read. Never scale that backlog
// into an apparent fraction of this sample.
fn idle_percentages(
    before: &BTreeMap<String, u64>,
    after: &BTreeMap<String, u64>,
    elapsed: Duration,
) -> BTreeMap<String, f64> {
    let window = elapsed.as_micros();
    if window == 0 || before.keys().ne(after.keys()) {
        return BTreeMap::new();
    }
    let mut remaining = window;
    let mut result = BTreeMap::new();
    for (name, counter) in after {
        let Some(delta) = counter.checked_sub(before[name]) else {
            return BTreeMap::new();
        };
        let Some(left) = remaining.checked_sub(u128::from(delta)) else {
            return BTreeMap::new();
        };
        remaining = left;
        // Truncate to tenths to keep summed state percentages within 100%.
        let tenths = u128::from(delta) * 1000 / window;
        result.insert(name.clone(), tenths as f64 / 10.);
    }
    result
}

struct Counters {
    aperf: Option<u64>,
    mperf: Option<u64>,
    sampled: Instant,
    states: BTreeMap<String, u64>,
    idle_sampled: Instant,
}

fn counters(cpus: &BTreeMap<u32, PathBuf>) -> BTreeMap<u32, Counters> {
    cpus.iter()
        .map(|(&id, p)| {
            (
                id,
                Counters {
                    aperf: read_msr(id, 0xe8),
                    mperf: read_msr(id, 0xe7),
                    sampled: Instant::now(),
                    states: idle(p),
                    idle_sampled: Instant::now(),
                },
            )
        })
        .collect()
}

#[derive(Serialize, Debug)]
/// One logical CPU’s activity during a sampling interval.
pub struct Thread {
    /// Busy time as a percentage of total CPU ticks.
    pub usage_pct: Option<f64>,
    /// APERF cycles per elapsed microsecond, including idle time.
    pub effective_mhz: Option<f64>,
    /// Estimated active MHz from APERF, MPERF and nominal frequency.
    pub active_mhz: Option<f64>,
    /// Scaling minus active frequency as a percentage of scaling MHz at 95% load or higher. A snapshot alone cannot diagnose clock stretching.
    pub loaded_clock_gap_pct: Option<f64>,
    /// Average MHz reported by the kernel.
    pub kernel_avg_mhz: Option<f64>,
    /// Scaling frequency in MHz at the end of the sample.
    pub scaling_mhz: Option<f64>,
    /// Maximum CPU frequency in MHz reported by cpufreq.
    pub max_mhz: Option<f64>,
    /// Preferred-core ranking from AMD P-State or CPPC.
    pub preferred_rank: Option<u64>,
    /// Percentage spent in each idle state. Empty for missing or inconsistent counters.
    pub idle_pct: BTreeMap<String, f64>,
}
/// Sample online CPUs for about 200 ms. Keys are logical CPU IDs.
pub fn sample() -> BTreeMap<u32, Thread> {
    sample_interval(false).0
}

pub(crate) fn sample_interval(power: bool) -> (BTreeMap<u32, Thread>, BTreeMap<String, f64>) {
    let cpus = online();
    let energy = power.then(energy_start);
    let before = ticks(&text("/proc/stat").unwrap_or_default());
    let initial = counters(&cpus);
    std::thread::sleep(Duration::from_millis(200));
    let after = ticks(&text("/proc/stat").unwrap_or_default());
    let end = counters(&cpus);
    let watts = energy.map(energy_finish).unwrap_or_default();
    let threads = cpus
        .into_iter()
        .map(|(id, p)| {
            let first = &initial[&id];
            let last = &end[&id];
            let micros = last.sampled.duration_since(first.sampled).as_secs_f64() * 1e6;
            let (old, new, m0, m1) = (first.aperf, last.aperf, first.mperf, last.mperf);
            let active_mhz = old.zip(new).zip(m0.zip(m1)).and_then(|((a, b), (c, d))| {
                let reference = number(p.join("acpi_cppc/nominal_freq"))?;
                let cycles = b.checked_sub(a)?;
                let ticks = d.checked_sub(c)?;
                (ticks > 0 && reference > 0 && cycles > 0)
                    .then(|| (cycles as f64 / ticks as f64 * reference as f64).round())
            });
            let effective_mhz = old
                .zip(new)
                .and_then(|(a, b)| b.checked_sub(a))
                .map(|d| (d as f64 / micros).round());
            let idle_pct = idle_percentages(
                &first.states,
                &last.states,
                last.idle_sampled.duration_since(first.idle_sampled),
            );
            let mhz = |key: &str| number(p.join("cpufreq").join(key)).map(|v| v as f64 / 1000.);
            let usage = before
                .get(&id)
                .zip(after.get(&id))
                .and_then(|(a, b)| busy(*a, *b));
            let scaling = mhz("scaling_cur_freq");
            let gap = active_mhz.zip(scaling).and_then(|(active, target)| {
                (usage.is_some_and(|v| v >= 95.) && target > 0.)
                    .then(|| ((target - active) / target * 1000.).round() / 10.)
            });
            (
                id,
                Thread {
                    usage_pct: usage,
                    active_mhz,
                    loaded_clock_gap_pct: gap,
                    effective_mhz,
                    kernel_avg_mhz: mhz("cpuinfo_avg_freq"),
                    scaling_mhz: scaling,
                    max_mhz: mhz("cpuinfo_max_freq"),
                    preferred_rank: rank(&p),
                    idle_pct,
                },
            )
        })
        .collect();
    (threads, watts)
}

/// Fixed AMD energy counters. One online logical CPU per sibling set.
pub fn core_power() -> BTreeMap<String, f64> {
    let counters = energy_start();
    if !counters.is_empty() {
        std::thread::sleep(Duration::from_millis(250))
    }
    energy_finish(counters)
}

type EnergyCounters = BTreeMap<String, (u32, u64, u32, Instant)>;

fn energy_start() -> EnergyCounters {
    let cpu = identity();
    if cpu.vendor.as_deref() != Some("AuthenticAMD") || !cpu.features.iter().any(|s| s == "rapl") {
        return BTreeMap::new();
    }
    let mut counters = BTreeMap::new();
    for (id, p) in online() {
        let Some(threads) = text(p.join("topology/thread_siblings_list")) else {
            continue;
        };
        if counters.contains_key(&threads) {
            continue;
        }
        if let (Some(unit), Some(start)) = (read_msr(id, 0xc0010299), read_msr(id, 0xc001029a)) {
            counters.insert(
                threads,
                (id, (unit >> 8) & 31, start as u32, Instant::now()),
            );
        }
    }
    counters
}

fn energy_finish(counters: EnergyCounters) -> BTreeMap<String, f64> {
    counters
        .into_iter()
        .filter_map(|(siblings, (id, exponent, start, time))| {
            let end = read_msr(id, 0xc001029a)? as u32;
            let joules = f64::from(end.wrapping_sub(start)) / (1u64 << exponent) as f64;
            Some((
                siblings,
                (joules / time.elapsed().as_secs_f64() * 1000.).round() / 1000.,
            ))
        })
        .collect()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn idle_deltas_must_fit_the_sample() {
        let states = |c1, c2| BTreeMap::from([("C1".into(), c1), ("C2".into(), c2)]);
        let sample =
            |a, b| idle_percentages(&states(10, 20), &states(a, b), Duration::from_micros(100));
        assert_eq!(sample(35, 95)["C2"], 75.);
        assert!(sample(10, 491).is_empty());
        assert!(sample(70, 80).is_empty());
        assert!(sample(9, 40).is_empty());
    }
    #[test]
    fn counters() {
        assert_eq!(ticks("cpu0 20 4 6 60 10 0 0 0 5 0")[&0], (100, 70));
        assert_eq!(busy((10, 2), (20, 4)), Some(80.));
        assert_eq!(busy((11, 2), (10, 1)), None);
    }
}
