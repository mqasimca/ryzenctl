mod cli;
mod monitor;
mod output;
use clap::{CommandFactory, Parser};

use cli::{Action, Cli, Command, Format, Profile};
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
    path::Path,
    process::ExitCode,
    time::{Duration, Instant},
};
type Result<T> = std::result::Result<T, Box<dyn Error>>;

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
