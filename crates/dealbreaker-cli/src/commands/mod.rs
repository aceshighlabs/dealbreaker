//! CLI subcommand implementations and shared helpers.

pub mod bench;
pub mod grade;
pub mod inspect;
pub mod migrate;
pub mod serve;
pub mod solve;

use std::io;

use dealbreaker::protocol::parse_strategy;
use dealbreaker::{microsoft_deal, presets, Game, Rules, SearchHints, SolveOptions, State};

use crate::args::Args;

pub(crate) const DEAL_FLAGS: &[&str] = &["--seed", "--ms", "--state", "--search"];

pub(crate) fn read_input(path: &str) -> Result<String, String> {
    if path == "-" {
        let mut buf = String::new();
        io::Read::read_to_string(&mut io::stdin(), &mut buf).map_err(|e| format!("stdin: {e}"))?;
        Ok(buf)
    } else {
        std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))
    }
}

pub(crate) fn check_not_both_stdin(spec: &str, a: &Args) -> Result<(), String> {
    if spec == "-" && a.get("--state") == Some("-") {
        return Err("cannot read both game rules and --state from stdin".into());
    }
    Ok(())
}

pub(crate) fn load_game(spec: &str, a: &Args) -> Result<Game, String> {
    let mut rules: Rules = if spec == "-" {
        let text = read_input("-")?;
        Rules::from_json(&text).map_err(|e| format!("stdin: {e}"))?
    } else {
        match presets::preset(spec) {
            Some(r) => r,
            None => {
                let text = std::fs::read_to_string(spec).map_err(|e| {
                    format!("{spec:?} is not a preset (see `list`) or a readable file: {e}")
                })?;
                Rules::from_json(&text).map_err(|e| format!("{spec}: {e}"))?
            }
        }
    };
    if let Some(json) = a.get("--search") {
        rules.search = merge_search(&rules.search, json)?;
    }
    Game::new(rules).map_err(|e| e.to_string())
}

/// The game's search hints with the fields given in `json` replaced.
pub(crate) fn merge_search(base: &SearchHints, json: &str) -> Result<SearchHints, String> {
    let bad = |e: serde_json::Error| format!("--search: {e}");
    let mut v = serde_json::to_value(base).map_err(bad)?;
    let patch: serde_json::Value = serde_json::from_str(json).map_err(bad)?;
    let (Some(obj), Some(p)) = (v.as_object_mut(), patch.as_object()) else {
        return Err("--search takes a JSON object, e.g. '{\"blocker_weight\": 4}'".into());
    };
    for (k, val) in p {
        obj.insert(k.clone(), val.clone());
    }
    serde_json::from_value(v).map_err(bad)
}

pub(crate) fn load_deal(game: &Game, a: &Args) -> Result<State, String> {
    if let Some(path) = a.get("--state") {
        let text = read_input(path)?;
        return game.state_from_json(&text).map_err(|e| e.to_string());
    }
    if let Some(n) = a.num::<u32>("--ms")? {
        return game
            .deal_ordered(&microsoft_deal(n))
            .map_err(|e| e.to_string());
    }
    Ok(game.deal(a.num::<u64>("--seed")?.unwrap_or(1)))
}

pub(crate) fn deal_for_seed(game: &Game, seed: u64, microsoft: bool) -> Result<State, String> {
    if microsoft {
        game.deal_ordered(&microsoft_deal(seed as u32))
            .map_err(|e| e.to_string())
    } else {
        Ok(game.deal(seed))
    }
}

pub(crate) fn search_opts(a: &Args) -> Result<SolveOptions, String> {
    let mut o = SolveOptions::default();
    if let Some(n) = a.num("--max-states")? {
        o.max_states = n;
    }
    if let Some(ms) = a.num("--timeout-ms")? {
        o.timeout_ms = Some(ms);
    }
    if let Some(s) = a.get("--strategy") {
        o.strategy = parse_strategy(s)?;
    }
    if a.has("--no-autoplay") {
        o.autoplay = false;
    }
    if a.has("--no-shorten") {
        o.shorten = false;
    }
    Ok(o)
}

pub(crate) fn parse_seed_range(range: &str) -> Result<(u64, u64), String> {
    let (lo, hi) = range
        .split_once("..")
        .and_then(|(l, h)| Some((l.parse::<u64>().ok()?, h.parse::<u64>().ok()?)))
        .ok_or_else(|| format!("--seeds wants A..B, got {range}"))?;
    if lo > hi {
        return Err(format!("--seeds start ({lo}) must be <= end ({hi})"));
    }
    if hi - lo == u64::MAX {
        return Err(format!("--seeds range too large: {range}"));
    }
    Ok((lo, hi))
}

/// Run a benchmark closure over `seeds`, in parallel when the `parallel` feature is enabled
/// (unless `--jobs 1` is passed). Results are returned in input seed order.
pub(crate) fn run_bench<T, F>(
    seeds: std::ops::RangeInclusive<u64>,
    jobs: Option<usize>,
    f: F,
) -> Result<Vec<T>, String>
where
    T: Send,
    F: Fn(u64) -> T + Sync + Send,
{
    if jobs == Some(0) {
        return Err("--jobs must be at least 1".into());
    }
    #[cfg(feature = "parallel")]
    {
        use rayon::prelude::*;
        if jobs == Some(1) {
            return Ok(seeds.map(f).collect());
        }
        if let Some(n) = jobs {
            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(n)
                .build()
                .map_err(|e| format!("failed to build thread pool: {e}"))?;
            return Ok(pool.install(|| seeds.into_par_iter().map(f).collect()));
        }
        Ok(seeds.into_par_iter().map(f).collect())
    }
    #[cfg(not(feature = "parallel"))]
    {
        let _ = jobs;
        Ok(seeds.map(f).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_merge_updates_and_validates() {
        let base = SearchHints::default();
        let merged = merge_search(&base, r#"{"blocker_weight": 4}"#).unwrap();
        assert_ne!(
            serde_json::to_value(&merged).unwrap(),
            serde_json::to_value(&base).unwrap()
        );
        assert!(merge_search(&base, "[]")
            .unwrap_err()
            .contains("JSON object"));
        assert!(merge_search(&base, "{bad").is_err());
    }
}
