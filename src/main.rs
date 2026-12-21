mod monitor;
mod output;
use clap::{CommandFactory, Parser, Subcommand};

use output::Format;
use ryzenctl::{
    benchmark, cpu, diagnostics,
    firmware::{self, Baseline, Comparison, Firmware, Section, catalog},
    hardware, telemetry,
};
use serde_json::{Value, json};
use std::{
    error::Error,
    fs::File,
    io::{self, IsTerminal, Read, Write},
    path::{Path, PathBuf},
    process::ExitCode,
    time::{Duration, Instant},
};
type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    /// Shortcut for --format json
    #[arg(long, global = true, conflicts_with = "format")]
    json: bool,
    /// Choose text, JSON or CSV output
    #[arg(long, global = true)]
    format: Option<Format>,
    /// Refresh interval in seconds, e.g. 0.5
    #[arg(long,global=true,value_parser=interval)]
    watch: Option<Duration>,
    /// Stop after N samples
    #[arg(long,global=true,value_parser=clap::value_parser!(u64).range(1..))]
    count: Option<u64>,
    /// Select a dot path, array index or JSON Pointer
    #[arg(long, global = true)]
    filter: Option<String>,
    /// Compact text or one JSON document per line
    #[arg(long, global = true, conflicts_with = "pretty")]
    compact: bool,
    /// Indent JSON even for repeated samples
    #[arg(long, global = true)]
    pretty: bool,
    /// Disable TUI colors (text output is always plain)
    #[arg(long, global = true)]
    no_color: bool,
    /// Include schema version, sequence number and timestamp in JSON
    #[arg(long, global = true)]
    envelope: bool,
    /// Add sample count, minimum, mean and maximum for numeric fields
    #[arg(long, global = true)]
    stats: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

fn interval(s: &str) -> std::result::Result<Duration, String> {
    s.parse::<f64>()
        .ok()
        .filter(|n| (0.1..=86400.).contains(n))
        .map(Duration::from_secs_f64)
        .ok_or("interval must be 0.1 to 86400 seconds".into())
}

#[derive(Subcommand)]
enum Command {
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
enum Profile {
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
enum Action {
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

fn file_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let mut buf = Vec::new();
    File::open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .take(65537)
        .read_to_end(&mut buf)?;
    if buf.len() > 65536 {
        return Err("reference exceeds 64 KiB".into());
    }
    Ok(serde_json::from_slice(&buf)?)
}

fn status() -> Result<Value> {
    let sample = telemetry::snapshot();
    let mut result = serde_json::to_value(&sample)?;
    result["cpu"] = json!({"temperature":sample.control_temperature()});
    Ok(result)
}

fn sample(
    command: &Command,
    code: &mut ExitCode,
    throttling: &mut diagnostics::Throttling,
) -> Result<Value> {
    Ok(match command {
        Command::Status => status()?,
        Command::Doctor => hardware::doctor(),
        Command::Info => hardware::info(),
        Command::Cpu => serde_json::to_value(cpu::sample())?,
        Command::Errors => diagnostics::errors(),
        Command::Stability => diagnostics::stability(),
        Command::Stretching => diagnostics::stretching(),
        Command::Cores => diagnostics::cores(),
        Command::X3d { pid } => diagnostics::x3d(*pid)?,
        Command::Throttling => throttling.sample(),
        Command::Topology => serde_json::to_value(cpu::topology())?,
        Command::Cache => serde_json::to_value(cpu::caches())?,
        Command::Memory => hardware::memory(),
        Command::Sensors => hardware::sensors(),
        Command::Timings => diagnostics::timings(),
        Command::Pbo => diagnostics::pbo(),
        Command::Fabric => diagnostics::fabric(),
        Command::Efficiency => diagnostics::efficiency(),
        Command::Power => hardware::power(),
        Command::Thermal => hardware::thermal(),
        Command::Voltage => hardware::voltage(),
        Command::Smu => telemetry::smu(),
        Command::Monitor => json!({"status":status()?,"threads":cpu::sample()}),
        Command::Benchmark { compare } => {
            if let Some(path) = compare {
                let previous = file_json(path)?;
                benchmark::run_against(&previous)?
            } else {
                benchmark::run()
            }
        }
        Command::Profile { action } => match action {
            Profile::Detect => serde_json::to_value(firmware::identify()?)?,
            Profile::List => catalog::list(None)?,
            Profile::Validate { file } => {
                json!({"valid":true,"profiles":catalog::list(file.as_deref())?})
            }
            Profile::Inspect { file } => catalog::cmo(file, false)?,
            Profile::Generate { file } => catalog::cmo(file, true)?,
        },
        Command::Bios {
            action: Some(Action::Identify),
        } => serde_json::to_value(firmware::identify()?)?,
        Command::Bios { action } => {
            let fw = Firmware::detect()?;
            match action {
                Some(Action::Baseline) => serde_json::to_value(fw.baseline()?)?,
                Some(Action::Diff { file }) => {
                    let reference: Baseline = file_json(file)?;
                    let result = fw.baseline()?.compare(&reference)?;
                    if result.values().any(|v| *v == Comparison::Changed) {
                        *code = ExitCode::from(2);
                    }
                    serde_json::to_value(result)?
                }
                _ => serde_json::to_value(fw.settings(match action {
                    Some(Action::Cpu) => Some(Section::Cpu),
                    Some(Action::Pbo) => Some(Section::Pbo),
                    Some(Action::Curve) => Some(Section::Curve),
                    Some(Action::Memory) => Some(Section::Memory),
                    Some(Action::Fans) => Some(Section::Fans),
                    Some(Action::Devices) => Some(Section::Devices),
                    Some(Action::Boot) => Some(Section::Boot),
                    _ => None,
                })?)?,
            }
        }
        Command::Completions { .. } => return Err("completions cannot be sampled".into()),
    })
}

fn run(cli: Cli) -> Result<ExitCode> {
    let cmd = cli.command.unwrap_or(Command::Status);
    if let Command::Completions { shell } = cmd {
        // Some completion generators panic on writer errors. Handle the pipe ourselves.
        let mut script = Vec::new();
        clap_complete::generate(shell, &mut Cli::command(), "ryzenctl", &mut script);
        io::stdout().lock().write_all(&script)?;
        return Ok(ExitCode::SUCCESS);
    }
    let default_json = matches!(
        cmd,
        Command::Bios {
            action: Some(Action::Export | Action::Baseline)
        } | Command::Profile {
            action: Profile::Generate { .. }
        }
    );
    let format = cli
        .format
        .unwrap_or(if cli.json || cli.envelope || default_json {
            Format::Json
        } else {
            Format::Text
        });
    if cli.envelope && format != Format::Json {
        return Err("--envelope requires JSON".into());
    }
    let monitor = matches!(cmd, Command::Monitor);
    let period = cli.watch.unwrap_or(Duration::from_secs(1));
    if monitor
        && format == Format::Text
        && cli.filter.is_none()
        && !cli.stats
        && io::stdout().is_terminal()
        && io::stdin().is_terminal()
    {
        monitor::run(
            period,
            cli.count,
            cli.no_color || std::env::var_os("NO_COLOR").is_some(),
        )?;
        return Ok(ExitCode::SUCCESS);
    }
    let limit = cli.count.unwrap_or(if cli.watch.is_some() || monitor {
        u64::MAX
    } else {
        1
    });
    let mut code = ExitCode::SUCCESS;
    let mut throttling = diagnostics::Throttling::default();
    let mut stats = output::Statistics::default();
    let mut out = io::stdout().lock();
    for i in 1..=limit {
        let start = Instant::now();
        let mut value = sample(&cmd, &mut code, &mut throttling)?;
        if let Some(path) = &cli.filter {
            value = output::filter(&value, path)?.clone()
        }
        if cli.stats {
            value = stats.push(value)
        }
        if cli.envelope {
            let epoch = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_millis();
            value = json!({"schema_version":1,"sample":i,"unix_ms":epoch,"data":value});
        }
        output::emit(
            &mut out,
            &value,
            format,
            cli.compact || (!cli.pretty && limit > 1 && format == Format::Json),
            i,
        )?;
        out.flush()?;
        if i < limit {
            std::thread::sleep(period.saturating_sub(start.elapsed()));
        }
    }
    Ok(code)
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    // Clap checks conflicts per subcommand before propagating global options.
    if cli.json && cli.format.is_some() {
        Cli::command()
            .error(
                clap::error::ErrorKind::ArgumentConflict,
                "--json conflicts with --format",
            )
            .exit();
    }
    if cli.compact && cli.pretty {
        Cli::command()
            .error(
                clap::error::ErrorKind::ArgumentConflict,
                "--compact conflicts with --pretty",
            )
            .exit();
    }
    match run(cli) {
        Ok(code) => code,
        Err(e)
            if e.downcast_ref::<io::Error>()
                .is_some_and(|e| e.kind() == io::ErrorKind::BrokenPipe) =>
        {
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("ryzenctl: {e}");
            ExitCode::FAILURE
        }
    }
}
