//! Shared helpers for the research benchmark examples.

use serde::Serialize;

#[derive(Serialize)]
pub struct WilsonInterval {
    pub lo: f64,
    pub hi: f64,
}

/// 95% Wilson score interval `(lo, hi)` for `k` successes out of `n` trials.
pub fn wilson_95(k: usize, n: usize) -> (f64, f64) {
    if n == 0 {
        return (0.0, 1.0);
    }
    let z = 1.959963984540054_f64;
    let nf = n as f64;
    let p = k as f64 / nf;
    let z2 = z * z;
    let denom = 1.0 + z2 / nf;
    let center = (p + z2 / (2.0 * nf)) / denom;
    let half = (z * (p * (1.0 - p) / nf + z2 / (4.0 * nf * nf)).sqrt()) / denom;
    (
        (center - half).clamp(0.0, 1.0),
        (center + half).clamp(0.0, 1.0),
    )
}

/// Conservative 95% Wilson CI: `[wilson_lo(wins, n), wilson_hi(wins + unknown, n)]`.
#[allow(dead_code)]
pub fn conservative_wilson(wins: usize, unknown: usize, n: usize) -> WilsonInterval {
    let (lo, _) = wilson_95(wins, n);
    let (_, hi) = wilson_95(wins + unknown, n);
    WilsonInterval { lo, hi }
}

/// Parse an inclusive seed range (`"1..=100"`, `"1..101"`, or `"100"`).
pub fn parse_range(spec: &str) -> (u64, u64) {
    if let Some((a, b)) = spec.split_once("..=") {
        (a.parse().expect("seed start"), b.parse().expect("seed end"))
    } else if let Some((a, b)) = spec.split_once("..") {
        let lo: u64 = a.parse().expect("seed start");
        let hi: u64 = b.parse().expect("seed end");
        (lo, hi.saturating_sub(1))
    } else {
        let n: u64 = spec.parse().expect("seed count");
        (1, n)
    }
}

/// Advance `i` and return the argument following `flag`, exiting cleanly if missing.
pub fn next_arg<'a>(args: &'a [String], i: &mut usize, flag: &str) -> &'a str {
    *i += 1;
    match args.get(*i) {
        Some(val) => val.as_str(),
        None => {
            eprintln!("error: missing value for {flag}");
            std::process::exit(2);
        }
    }
}

/// Serialize `value` as pretty JSON and write it to `out_path` (or stdout if `None`).
pub fn write_json_out<T: Serialize>(value: &T, out_path: Option<&str>) {
    let json = serde_json::to_string_pretty(value).expect("serialize JSON");
    if let Some(path) = out_path {
        std::fs::write(path, json).expect("write output JSON");
        eprintln!("Wrote {path}");
    } else {
        println!("{json}");
    }
}
