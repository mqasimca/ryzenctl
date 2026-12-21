//! Shared command definitions for the executable and its manual pages.
use clap::{Parser, Subcommand, ValueEnum};
use std::{path::PathBuf, time::Duration};

#[derive(Clone, Copy, Debug, ValueEnum, PartialEq, Eq)]
pub enum Format {
    Text,
    Json,
    Csv,
}

#[derive(Parser)]
#[command(version, about)]
pub struct Cli {
    /// Shortcut for --format json
    #[arg(long, global = true, conflicts_with = "format")]
    pub json: bool,
    /// Choose text, JSON or CSV output
    #[arg(long, global = true)]
    pub format: Option<Format>,
    /// Refresh interval in seconds, e.g. 0.5
    #[arg(long,global=true,value_parser=interval)]
    pub watch: Option<Duration>,
    /// Stop after N samples
    #[arg(long,global=true,value_parser=clap::value_parser!(u64).range(1..))]
    pub count: Option<u64>,
    /// Select a dot path, array index or JSON Pointer
    #[arg(long, global = true)]
    pub filter: Option<String>,
    /// Compact text or one JSON document per line
    #[arg(long, global = true, conflicts_with = "pretty")]
    pub compact: bool,
    /// Indent JSON even for repeated samples
    #[arg(long, global = true)]
    pub pretty: bool,
    /// Disable TUI colors (text output is always plain)
    #[arg(long, global = true)]
    pub no_color: bool,
    /// Include schema version, sequence number and timestamp in JSON
    #[arg(long, global = true)]
    pub envelope: bool,
    /// Add sample count, minimum, mean and maximum for numeric fields
    #[arg(long, global = true)]
    pub stats: bool,
    #[command(subcommand)]
    pub command: Option<Command>,
}

fn interval(s: &str) -> std::result::Result<Duration, String> {
    s.parse::<f64>()
        .ok()
        .filter(|n| (0.1..=86400.).contains(n))
        .map(Duration::from_secs_f64)
        .ok_or("interval must be 0.1 to 86400 seconds".into())
}

#[derive(Subcommand)]
pub enum Command {
    /// Sample current Linux sensors and policy (default)
    Status,
    /// Processor identity, CPUID, board and kernel
    Info,
    /// Check readable interfaces and firmware coverage
    Doctor,
    /// Logical CPU usage, clocks, preferred rankings and idle states
    Cpu,
    /// Current-boot machine check and hardware error records
    Errors,
    /// Correlate kernel errors with stored per-core Curve Optimizer offsets
    Stability,
    /// Screen for persistent loaded clock gaps during five passive intervals
    Stretching,
    /// Physical core activity, preference, clocks and efficiency estimates
    Cores,
    /// L3 cache groups and optional last CPU placement of each process thread
    X3d {
        /// Observe tasks for this process without changing affinity
        #[arg(long, value_parser=clap::value_parser!(u32).range(1..))]
        pid: Option<u32>,
    },
    /// Thermal counters and changes between observations
    Throttling,
    /// Packages, cores, SMT siblings and shared L3 domains
    Topology,
    /// Cache instances, sharing, line sizes and associativity
    Cache,
    /// DIMMs, stored timings, live temperatures and available clocks
    Memory,
    /// Live hwmon temperatures, fans, voltages, currents and power
    Sensors,
    /// Stored DRAM timings grouped by function, including Auto selectors
    Timings,
    /// Stored Precision Boost Overdrive settings and available SMU readings
    Pbo,
    /// Configured memory rate, nominal MCLK and available live clock ratios
    Fabric,
    /// Observe package energy and CPU activity without starting a workload
    Efficiency,
    /// RAPL and hwmon power in watts
    Power,
    /// Temperature sensors and fan speeds
    Thermal,
    /// Voltage and current sensors
    Voltage,
    /// Read supported SMU metrics
    Smu,
    /// Interactive dashboard (q to quit) or streaming snapshots
    Monitor,
    /// Short CPU and memory workloads. Compare against prior JSON if supplied
    Benchmark {
        /// Compare with a previous benchmark JSON file
        #[arg(long)]
        compare: Option<PathBuf>,
    },
    /// Generate shell completion code on stdout
    Completions { shell: clap_complete::Shell },
    /// Read stored firmware settings
    Bios {
        #[command(subcommand)]
        action: Option<Action>,
    },
    /// Inspect catalog coverage and offline ASUS files
    Profile {
        #[command(subcommand)]
        action: Profile,
    },
}

#[derive(Subcommand)]
pub enum Profile {
    /// Match local board and BIOS without reading EFI variables
    Detect,
    /// List supported board and version pairs
    List,
    /// Check the bundled catalog, a JSON catalog or a generated offline layout
    Validate { file: Option<PathBuf> },
    /// Check packed structure lengths in an ASUS CMO file
    Inspect { file: PathBuf },
    /// Generate a reviewable field layout as JSON without dumping values
    Generate { file: PathBuf },
}
#[derive(Subcommand)]
pub enum Action {
    /// Show board, BIOS, core count and layout coverage without EFI reads
    Identify,
    /// Show all supported stored settings (default)
    Settings,
    /// Show base clock and Curve Optimizer mode
    Cpu,
    /// Show Precision Boost Overdrive and limit selectors
    Pbo,
    /// Show signed Curve Optimizer offsets by physical core
    Curve,
    /// Show stored memory timings, voltage selectors and clock controls
    Memory,
    /// Show fan header profile selections
    Fans,
    /// Show onboard controller and peripheral selections
    Devices,
    /// Show Fast Boot, CSM and NumLock selections
    Boot,
    /// Export decoded fields as JSON
    Export,
    /// Print firmware block fingerprints as JSON
    Baseline,
    /// Compare against baseline JSON (exit 2 on changes)
    Diff { file: PathBuf },
}
