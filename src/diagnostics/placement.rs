use crate::{cpu, telemetry};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, io};

fn cache_candidate<'a>(name: &str, domains: &'a BTreeMap<String, String>) -> Option<&'a str> {
    // Deliberately narrow heuristic. Cache groups do not establish CCD numbering.
    if !name.contains("X3D") || !matches!(domains.len(), 1 | 2) {
        return None;
    }
    let mut large = None;
    for (cpus, size) in domains {
        match size.as_str() {
            "98304K" if large.is_none() => large = Some(cpus.as_str()),
            "32768K" => (),
            _ => return None,
        }
    }
    large
}

// Field 2 (comm) may contain spaces, closing parentheses and non-UTF8 bytes.
// Starting at field 3, read state, starttime (22) and processor (39).
fn stat(bytes: &[u8]) -> Option<(&str, u64, u32)> {
    let end = bytes.iter().rposition(|b| *b == b')')?;
    let mut fields = std::str::from_utf8(&bytes[end + 1..])
        .ok()?
        .split_ascii_whitespace();
    Some((
        fields.next()?,
        fields.nth(18)?.parse().ok()?,
        fields.nth(16)?.parse().ok()?,
    ))
}

fn placement(pid: u32, topology: &cpu::Topology) -> io::Result<Value> {
    let domains: BTreeMap<_, _> = topology
        .cores
        .iter()
        .flat_map(|core| core.thread_ids().map(|id| (id, core.l3_shared.as_deref())))
        .collect();
    let mut threads = BTreeMap::new();
    let mut last_cpu_groups = BTreeMap::<&str, Vec<u32>>::new();
    let mut skipped = 0;
    for entry in fs::read_dir(format!("/proc/{pid}/task"))? {
        let Ok(entry) = entry else {
            skipped += 1;
            continue;
        };
        let Ok(tid) = entry.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        let Ok(bytes) = fs::read(entry.path().join("stat")) else {
            skipped += 1;
            continue;
        };
        let Some((state, start, last_cpu)) = stat(&bytes) else {
            skipped += 1;
            continue;
        };
        let domain = domains.get(&last_cpu).copied().flatten();
        last_cpu_groups
            .entry(domain.unwrap_or("unknown"))
            .or_default()
            .push(tid);
        threads.insert(
            tid,
            json!({"state":state,"start_ticks":start,"last_cpu":last_cpu,
            "l3_shared":domain}),
        );
    }
    for ids in last_cpu_groups.values_mut() {
        ids.sort_unstable();
    }
    Ok(
        json!({"pid":pid,"threads":threads,"skipped_threads":skipped,
        "thread_ids_by_last_l3":last_cpu_groups}),
    )
}

/// Show cache domains and optionally each task's last scheduled CPU, without changing affinity.
pub fn x3d(pid: Option<u32>) -> io::Result<Value> {
    let topology = cpu::topology();
    let name = cpu::identity().name.unwrap_or_default();
    let candidate = cache_candidate(&name, &topology.l3_domains);
    let mut result = json!({
        "l3_domains":topology.l3_domains,
        "likely_vcache_threads":candidate,
        "preference":telemetry::x3d_preference()
    });
    if let Some(pid) = pid {
        result["process"] = placement(pid, &topology)?;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ambiguous_or_non_x3d_is_unknown() {
        let mut domains = BTreeMap::from([
            ("0-7".into(), "98304K".into()),
            ("8-15".into(), "32768K".into()),
        ]);
        assert_eq!(cache_candidate("Ryzen X3D", &domains), Some("0-7"));
        assert_eq!(cache_candidate("Ryzen", &domains), None);
        domains.insert("8-15".into(), "98304K".into());
        assert_eq!(cache_candidate("Ryzen X3D", &domains), None);
    }

    #[test]
    fn task_name_cannot_shift_processor_field() {
        let fields = (4..=40)
            .map(|id| id.to_string())
            .collect::<Vec<_>>()
            .join(" ");
        let data = format!("31 (my ) task) S {fields}");
        assert_eq!(stat(data.as_bytes()), Some(("S", 22, 39)));
        assert!(stat(b"31 (x) R 0").is_none());
    }
}
