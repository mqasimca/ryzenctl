use crate::{
    cpu,
    firmware::{self, Firmware, Section},
};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    process::Command,
};

const LIMIT: usize = 200;
// Only match record headers, not boot notices or follow-up lines (addresses, syndromes).
const HEADERS: &str = r"(?i)(hardware error.*(MC[0-9]+_STATUS|Machine Check:|event severity)|mce:.*(Machine Check:|Machine check events logged)|machine check exception)";

#[derive(Debug, Serialize)]
struct Event {
    unix_us: Option<u64>,
    kind: &'static str,
    severity: &'static str,
    cpu: Option<u32>,
    bank: Option<u32>,
    package: Option<u64>,
    core: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    curve_offset: Option<i64>,
}

fn leading_number(s: &str) -> Option<u32> {
    let s = s.trim_start();
    let n = s.bytes().take_while(u8::is_ascii_digit).count();
    s[..n].parse().ok()
}

fn parse(message: &str, unix_us: Option<u64>) -> Option<Event> {
    let m = message.to_ascii_lowercase();
    let (kind, bank) = if let Some((head, _)) = m.split_once("_status[")
        && let Some((_, n)) = head.rsplit_once("mc")
    {
        ("amd_mca", n.parse().ok())
    } else if m.contains("machine check events logged") {
        ("mce_notice", None)
    } else if m.contains("machine check:") || m.contains("machine check exception") {
        (
            "machine_check",
            m.split_once("bank ").and_then(|(_, s)| leading_number(s)),
        )
    } else if m.contains("event severity") {
        ("apei", None)
    } else {
        return None;
    };
    let cpu = m
        .split_once("cpu:")
        .or_else(|| m.split_once("cpu "))
        .and_then(|(_, s)| leading_number(s));
    let severity = if m.contains("uncorrected") || m.contains("|ue|") {
        "uncorrected"
    } else if m.contains("corrected") || m.contains("|ce|") {
        "corrected"
    } else if m.contains("deferred") {
        "deferred"
    } else if m.contains("fatal") {
        "fatal"
    } else if m.contains("recoverable") {
        "recoverable"
    } else {
        "unknown"
    };
    Some(Event {
        unix_us,
        kind,
        severity,
        cpu,
        bank,
        package: None,
        core: None,
        curve_offset: None,
    })
}

fn journal() -> Result<(Vec<Event>, bool), &'static str> {
    let query = |args: &[&str]| {
        Command::new("/usr/bin/journalctl")
            .args([
                "--boot=0",
                "--dmesg",
                "--no-pager",
                "--output=json",
                "--output-fields=MESSAGE",
            ])
            .args(args)
            .output()
            .map_err(|_| "journalctl_unavailable")
    };
    // With --grep, exit 1 can also mean no records. Check kernel log access first.
    let probe = query(&["--lines=1"])?;
    if !probe.status.success() || probe.stdout.is_empty() {
        return Err("kernel_journal_unavailable");
    }
    let result = query(&["--grep", HEADERS, "--lines", &(LIMIT + 1).to_string()])?;
    if !result.status.success() {
        if result.status.code() == Some(1) && result.stdout.is_empty() && result.stderr.is_empty() {
            return Ok((Vec::new(), false));
        }
        return Err("journal_query_failed");
    }
    decode_rows(&result.stdout)
}

fn decode_rows(data: &[u8]) -> Result<(Vec<Event>, bool), &'static str> {
    // --grep with --lines returns newest first. Fetch one extra to detect truncation.
    let mut lines = data.split(|b| *b == b'\n').filter(|l| !l.is_empty());
    let mut records = Vec::new();
    for line in lines.by_ref().take(LIMIT) {
        let row: Value = serde_json::from_slice(line).map_err(|_| "invalid_journal_record")?;
        let msg = row["MESSAGE"].as_str().ok_or("invalid_journal_message")?;
        let time = row["__REALTIME_TIMESTAMP"]
            .as_str()
            .and_then(|s| s.parse().ok());
        if let Some(event) = parse(msg, time) {
            records.push(event);
        }
    }
    Ok((records, lines.next().is_some()))
}

/// Map numeric offsets only when one package has a unique, complete set of core IDs.
pub fn offsets(topology: &cpu::Topology) -> Result<BTreeMap<u64, i64>, &'static str> {
    let settings = Firmware::detect()
        .and_then(|fw| fw.settings(Some(Section::Curve)))
        .map_err(|_| "firmware_unavailable")?;
    let curve = settings
        .sections
        .get(&Section::Curve)
        .filter(|m| !m.is_empty())
        .ok_or("per_core_mode_unavailable")?;
    let packages = topology
        .cores
        .iter()
        .map(|c| c.package)
        .collect::<BTreeSet<_>>();
    let ids = topology
        .cores
        .iter()
        .filter_map(|c| c.core)
        .collect::<BTreeSet<_>>();
    if packages.len() != 1
        || packages.contains(&None)
        || ids.len() != topology.cores.len()
        || ids.len() != curve.len()
        || ids.iter().copied().ne(0..curve.len() as u64)
    {
        return Err("ambiguous_topology");
    }
    Ok(curve
        .iter()
        .filter_map(|(id, v)| match v {
            firmware::Value::Number(n) => Some((id.parse().ok()?, *n)),
            _ => None,
        })
        .collect())
}

fn correlate(records: &mut [Event], topology: &cpu::Topology, curve: Option<&BTreeMap<u64, i64>>) {
    for event in records {
        let Some(cpu) = event.cpu else { continue };
        let mut matches = topology
            .cores
            .iter()
            .filter(|c| c.thread_ids().any(|id| id == cpu));
        if let Some(c) = matches.next()
            && matches.next().is_none()
        {
            event.core = c.core;
            event.package = c.package;
            event.curve_offset = c.core.and_then(|id| curve?.get(&id).copied());
        }
    }
}

fn report(stability: bool) -> Value {
    let topo = cpu::topology();
    let curve = stability.then(|| offsets(&topo));
    let mut report = json!({"scope":"current_boot","source":"kernel_journal","record_limit":LIMIT});
    if let Some(result) = &curve {
        match result {
            Ok(map) => {
                report["curve_status"] = json!(if map.len() == topo.cores.len() {
                    "mapped"
                } else {
                    "partial"
                });
                report["curve_offsets"] = json!(map);
            }
            Err(reason) => report["curve_status"] = json!(reason),
        }
        report["interpretation"] = json!(
            "Reporting CPU and stored offset are context only. Logs cannot establish cause or stability."
        );
    }
    match journal() {
        Err(reason) => {
            report["status"] = json!(reason);
            report["records"] = Value::Null;
        }
        Ok((mut records, truncated)) => {
            correlate(
                &mut records,
                &topo,
                curve.as_ref().and_then(|r| r.as_ref().ok()),
            );
            let mut severity = BTreeMap::new();
            for event in &records {
                *severity.entry(event.severity).or_insert(0usize) += 1;
            }
            report["status"] = json!(if records.is_empty() {
                "no_matching_records"
            } else {
                "records_found"
            });
            report["truncated"] = json!(truncated);
            report["by_severity"] = json!(severity);
            report["record_count"] = json!(records.len());
            report["records"] = json!(records);
        }
    }
    report
}

/// Read selected current-boot kernel error headers without exporting the raw journal.
pub fn errors() -> Value {
    report(false)
}

/// Correlate reporting CPUs with stored offsets where the topology is unambiguous.
pub fn stability() -> Value {
    report(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn journal_limit_and_redaction() -> Result<(), &'static str> {
        let line = r#"{"__REALTIME_TIMESTAMP":"1234","MESSAGE":"mce: Machine check events logged private info"}"#;
        let input = format!("{line}\n").repeat(LIMIT + 1);
        let (records, truncated) = decode_rows(input.as_bytes())?;
        assert!(truncated);
        assert_eq!(records.len(), LIMIT);
        assert_eq!(records[0].unix_us, Some(1234));
        assert!(!json!(records).to_string().contains("private info"));
        assert!(decode_rows(b"broken").is_err());
        Ok(())
    }

    #[test]
    fn recognizes_headers_without_counting_boot_or_detail_lines() -> Result<(), &'static str> {
        for s in [
            "MCE: In-kernel MCE decoding enabled.",
            "[Hardware Error]: Error Addr: 0x0",
        ] {
            assert!(parse(s, None).is_none());
        }
        let event = parse(
            "mce: [Hardware Error]: CPU 17: Machine Check: 0 Bank 4: 0",
            Some(42),
        )
        .ok_or("missing")?;
        assert_eq!(
            (event.cpu, event.bank, event.unix_us),
            (Some(17), Some(4), Some(42))
        );
        let unknown = parse("mce: Machine check events logged", None).ok_or("missing")?;
        assert_eq!(unknown.cpu, None);
        assert_eq!(
            parse("[Hardware Error]: event severity: uncorrected", None)
                .ok_or("missing")?
                .severity,
            "uncorrected"
        );
        Ok(())
    }
    #[test]
    fn sibling_maps_to_core_not_logical_index() -> Result<(), &'static str> {
        let mut records = [
            parse(
                "[Hardware Error]: CPU:17 (1:2:3) MC12_STATUS[-|CE|MiscV]",
                None,
            )
            .ok_or("missing")?,
            parse("[Hardware Error]: CPU:39 MC0_STATUS[-|UE|PCC]", None).ok_or("missing")?,
        ];
        let topo = cpu::Topology {
            physical_cores: 1,
            online_threads: 2,
            l3_domains: BTreeMap::new(),
            highest_ranked_threads: vec![],
            cores: vec![cpu::Core {
                package: Some(0),
                core: Some(1),
                die: None,
                threads: "1,17".into(),
                l3_shared: None,
                preferred_rank: None,
            }],
        };
        correlate(&mut records, &topo, Some(&BTreeMap::from([(1, -15)])));
        assert_eq!(
            (
                records[0].bank,
                records[0].severity,
                records[0].curve_offset
            ),
            (Some(12), "corrected", Some(-15))
        );
        assert_eq!(
            (records[1].severity, records[1].curve_offset),
            ("uncorrected", None)
        );
        Ok(())
    }
}
