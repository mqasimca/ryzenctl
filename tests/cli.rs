use std::process::Command;

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_ryzenctl"))
}

#[test]
fn only_read_commands() -> std::io::Result<()> {
    let help = cli().args(["bios", "--help"]).output()?;
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("baseline"));
    for arg in ["write", "set", "flash", "apply", "reset"] {
        let output = cli().args(["bios", arg]).output()?;
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
    }
    Ok(())
}

#[test]
fn json_status_works_without_firmware_access() -> Result<(), Box<dyn std::error::Error>> {
    let output = cli().args(["status", "--json"]).output()?;
    assert!(output.status.success());
    let status: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    assert!(status["temperatures_c"].is_object());
    assert!(status["memory_clocks"]["status"].is_string());
    Ok(())
}

#[test]
fn json_commands() -> Result<(), Box<dyn std::error::Error>> {
    for name in [
        "info", "doctor", "topology", "cache", "cpu", "memory", "voltage", "thermal", "power",
        "smu", "monitor",
    ] {
        let out = cli().args([name, "--json", "--count", "1"]).output()?;
        assert!(
            out.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let _: serde_json::Value = serde_json::from_slice(&out.stdout)?;
    }
    Ok(())
}
#[test]
fn streaming_and_invalid_arguments() -> Result<(), Box<dyn std::error::Error>> {
    let out = cli()
        .args([
            "profile",
            "list",
            "--watch",
            "0.1",
            "--envelope",
            "--count",
            "2",
        ])
        .output()?;
    let records = String::from_utf8(out.stdout)?;
    let parsed = records
        .lines()
        .map(serde_json::from_str::<serde_json::Value>)
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed[1]["sample"], 2);
    assert_eq!(parsed[1]["schema_version"], 1);
    for args in [
        ["--count", "0"],
        ["--watch", "NaN"],
        ["--filter", "bad_path"],
    ] {
        assert!(!cli().args(args).output()?.status.success());
    }
    Ok(())
}

#[test]
fn offline_validation() -> std::io::Result<()> {
    assert!(
        cli()
            .args(["profile", "validate", "profiles/layouts.json"])
            .output()?
            .status
            .success()
    );
    assert!(
        !cli()
            .args(["profile", "inspect", "Cargo.toml"])
            .output()?
            .status
            .success()
    );
    assert!(
        !cli()
            .args(["profile", "validate", "Cargo.toml"])
            .output()?
            .status
            .success()
    );
    assert!(cli().args(["completions", "zsh"]).output()?.stdout.len() > 100);
    Ok(())
}

#[test]
fn completion_pipes_can_close_early() -> std::io::Result<()> {
    for shell in ["zsh", "bash", "fish", "powershell", "elvish"] {
        let (reader, writer) = std::io::pipe()?;
        drop(reader);
        let out = cli().args(["completions", shell]).stdout(writer).output()?;
        assert!(
            out.status.success() && out.stderr.is_empty(),
            "{shell}: {:?}",
            out
        );
    }
    Ok(())
}

#[test]
fn conflicting_global_flags_across_commands() -> std::io::Result<()> {
    for args in [
        &["--format", "csv", "status", "--json"][..],
        &["--compact", "status", "--pretty"],
    ] {
        let out = cli().args(args).output()?;
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
    }
    Ok(())
}

#[test]
fn monitor_exposes_status_temperature() -> Result<(), Box<dyn std::error::Error>> {
    let out = cli()
        .args([
            "monitor",
            "--filter",
            "status.cpu.temperature",
            "--count",
            "1",
            "--json",
        ])
        .output()?;
    assert!(out.status.success());
    let temp: serde_json::Value = serde_json::from_slice(&out.stdout)?;
    assert!(temp.is_number() || temp.is_null());
    Ok(())
}

#[test]
fn passive_diagnostics_formats() -> Result<(), Box<dyn std::error::Error>> {
    for (cmd, field) in [
        ("errors", "status"),
        ("stability", "curve_status"),
        ("stretching", "threads"),
        ("cores", "cores"),
        ("x3d", "l3_domains"),
        ("throttling", "available"),
        ("sensors", "temperatures_c"),
        ("timings", "trained"),
        ("pbo", "stored"),
        ("fabric", "live"),
        ("efficiency", "energy_status"),
    ] {
        let out = cli().args([cmd, "--json"]).output()?;
        assert!(out.status.success(), "{cmd}");
        let value: serde_json::Value = serde_json::from_slice(&out.stdout)?;
        assert!(value.get(field).is_some(), "{cmd}");
        let out = cli().args([cmd, "--format", "csv"]).output()?;
        assert!(out.status.success(), "{cmd}");
        let mut reader = csv::Reader::from_reader(out.stdout.as_slice());
        assert_eq!(reader.headers()?.len(), 3);
        assert!(reader.records().next().transpose()?.is_some());
    }
    Ok(())
}

#[test]
fn observe_current_process_and_counter_history() -> Result<(), Box<dyn std::error::Error>> {
    let pid = std::process::id().to_string();
    let out = cli().args(["x3d", "--pid", &pid, "--json"]).output()?;
    let data: serde_json::Value = serde_json::from_slice(&out.stdout)?;
    assert!(data["process"]["threads"][&pid]["last_cpu"].is_u64());
    assert!(!cli().args(["x3d", "--pid", "0"]).output()?.status.success());
    let out = cli()
        .args([
            "throttling",
            "--watch",
            "0.1",
            "--count",
            "2",
            "--filter",
            "interval_ms",
            "--json",
        ])
        .output()?;
    let rows = serde_json::Deserializer::from_slice(&out.stdout)
        .into_iter::<serde_json::Value>()
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(rows.len(), 2);
    assert!(rows[0].is_null() && rows[1].is_u64());
    Ok(())
}
