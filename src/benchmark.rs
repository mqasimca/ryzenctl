//! Short, bounded, in-memory workloads. No persistence or changes to CPU policy.
use serde_json::{Value, json};
use std::{hint::black_box, time::Instant};

fn dependent_ops() -> f64 {
    let mut x = black_box(12345u64);
    let start = Instant::now();
    for _ in 0..8_000_000 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
    }
    black_box(x);
    8. / start.elapsed().as_secs_f64()
}

fn thread_count() -> usize {
    std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(64)
}

/// Run bounded CPU, memory triad and pointer-chase workloads in RAM.
pub fn run() -> Value {
    let threads = thread_count();
    let single = dependent_ops();
    let start = Instant::now();
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(dependent_ops);
        }
    });
    let parallel = 8. * threads as f64 / start.elapsed().as_secs_f64();
    const N: usize = 4 * 1024 * 1024;
    let mut dst = vec![0u64; N];
    let a = vec![1u64; N];
    let b = vec![2u64; N];
    let mut triad = Vec::new();
    for _ in 0..5 {
        let start = Instant::now();
        for ((x, y), z) in dst.iter_mut().zip(black_box(&a)).zip(black_box(&b)) {
            *x = y.wrapping_add(z.wrapping_mul(3));
        }
        black_box(&dst);
        triad.push(24. * N as f64 / 1e9 / start.elapsed().as_secs_f64());
    }
    triad.sort_by(f64::total_cmp);
    // Insert each new index into a single pseudo-random cycle.
    let mut next = vec![0u32; N];
    let mut x = 1u64;
    for i in 1..N {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1);
        let j = ((x >> 32) as usize) % i;
        next[i] = next[j];
        next[j] = i as u32;
    }
    let start = Instant::now();
    let mut pos = 0;
    for _ in 0..N {
        pos = next[pos] as usize;
    }
    black_box(pos);
    let latency = start.elapsed().as_secs_f64() * 1e9 / N as f64;
    json!({"workload":"v1","debug_build":cfg!(debug_assertions),"threads":threads,
 "single_million_iterations_s":single,"parallel_million_iterations_s":parallel,
 "triad_gb_s":triad[2],"pointer_chase_16mib_ns":latency})
}

const METRICS: [&str; 4] = [
    "single_million_iterations_s",
    "parallel_million_iterations_s",
    "triad_gb_s",
    "pointer_chase_16mib_ns",
];

fn metric(report: &Value, key: &str) -> Result<f64, &'static str> {
    report[key]
        .as_f64()
        .filter(|v| *v > 0.)
        .ok_or("missing or invalid benchmark metric")
}

fn configuration(report: &Value) -> Result<(bool, u64), &'static str> {
    match (
        report["workload"].as_str(),
        report["debug_build"].as_bool(),
        report["threads"].as_u64(),
    ) {
        (Some("v1"), Some(debug), Some(threads @ 1..=64)) => Ok((debug, threads)),
        _ => Err("invalid or unsupported benchmark configuration"),
    }
}

/// Check compatibility before starting the CPU and memory workloads.
pub fn run_against(reference: &Value) -> Result<Value, &'static str> {
    if configuration(reference)? != (cfg!(debug_assertions), thread_count() as u64) {
        return Err("benchmark build mode or thread count differs");
    }
    for key in METRICS {
        metric(reference, key)?;
    }
    compare(&run(), reference)
}

/// Return percentage changes against a matching workload, build mode and thread count.
pub fn compare(current: &Value, reference: &Value) -> Result<Value, &'static str> {
    if configuration(current)? != configuration(reference)? {
        return Err("benchmark build mode or thread count differs");
    }
    let mut delta = serde_json::Map::new();
    for key in METRICS {
        let change = (metric(current, key)? / metric(reference, key)? - 1.) * 100.;
        if !change.is_finite() {
            return Err("benchmark change exceeds numeric range");
        }
        delta.insert(key.to_owned(), json!(change));
    }
    Ok(json!({"current":current,"change_pct":delta}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compare_runs() -> Result<(), &'static str> {
        assert!(compare(&json!({}), &json!({})).is_err());
        let mut a = json!({"workload":"v1","threads":2,"debug_build":false});
        assert!(compare(&a, &a).is_err());
        for key in METRICS {
            a[key] = json!(100);
        }
        let mut b = a.clone();
        b[METRICS[0]] = json!(125);
        assert_eq!(compare(&b, &a)?["change_pct"][METRICS[0]], 25.);
        for bad in [Value::Null, json!(-1), json!(0), json!(1e-308)] {
            b[METRICS[0]] = bad;
            assert!(compare(&a, &b).is_err());
        }
        b = a.clone();
        b["threads"] = json!(8);
        assert!(compare(&b, &a).is_err());
        Ok(())
    }
}
