//! Command-line argument parsing and usage/help text.

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub const USAGE: &str = "\
dealbreaker: solve patience (solitaire) games

USAGE:
    dealbreaker list
    dealbreaker rules <GAME>
    dealbreaker validate <GAME> [--state FILE] [--json]
    dealbreaker deal  <GAME> [DEAL]
    dealbreaker solve <GAME> [DEAL] [SEARCH] [--json]
    dealbreaker hint  <GAME> [DEAL] [SEARCH] [--samples N] [--json]
    dealbreaker replay <GAME> [DEAL] --steps FILE [--legal] [--json]
    dealbreaker best  <GAME> [DEAL] [SEARCH] [--json]
    dealbreaker grade <GAME> [DEAL | --seeds A..B [--microsoft]] [--playouts N] [--cutoffs E,M] [--jobs N] [SEARCH] [--json] [--verbose]
    dealbreaker bench <GAME> --seeds A..B [--microsoft] [--best] [--jobs N] [SEARCH] [--json] [--verbose]
    dealbreaker serve <GAME> [--search JSON]
    dealbreaker migrate-rules <FILE> [--in-place]
    dealbreaker --version

`validate` checks that a rules file (and optional `--state` JSON) is valid.

`replay` plays a list of steps (a JSON array, or `solve --json` output) from a deal and prints
the position after each one; `--legal` adds every legal step at each position.

`best` finds the highest score for games played for points; `bench --best` reports scores.

`serve` loads GAME once, reads one JSON request per line from stdin (`deal`, `solve`, `best`,
`hint`, `hints`, `grade`, `find_deal`, `safe_steps`, `autocomplete`, `describe_step`,
`describe_steps`, `last_winnable`, `legal_steps`, `play_step`, `validate`, `is_won`, `score`,
`rules`, `quit`), and writes one JSON response line per request to stdout.

GAME is a preset id (see `list`), a path to a rules JSON file, or `-` for stdin.

DEAL (default: --seed 1):
    --seed N          deal from a seed
    --ms N            Microsoft FreeCell deal number (FreeCell-layout games)
    --state FILE      a position as JSON (`deal` prints the format; `-` for stdin)

SEARCH:
    --max-states N    budget of distinct positions (default 2000000)
    --timeout-ms N    wall-clock time limit in milliseconds
    --strategy S      auto | dfs | best-first (default auto)
    --no-autoplay     don't play safe foundation moves automatically
    --no-shorten      don't shorten winning lines (faster when only solvability matters)
    --search JSON     override the game's search hints, e.g. '{\"blocker_weight\": 4}'
                      (speed only: verdicts never change)
";

const VALUE_FLAGS: &[&str] = &[
    "--seed",
    "--ms",
    "--state",
    "--max-states",
    "--timeout-ms",
    "--strategy",
    "--seeds",
    "--jobs",
    "--samples",
    "--playouts",
    "--cutoffs",
    "--search",
    "--steps",
];

const BOOL_FLAGS: &[&str] = &[
    "--json",
    "--legal",
    "--no-autoplay",
    "--no-shorten",
    "--microsoft",
    "--best",
    "--verbose",
    "--in-place",
    "--help",
    "-h",
    "--version",
    "-V",
];

#[derive(Debug)]
pub struct Args {
    pub rest: Vec<String>,
    pub flags: Vec<(String, Option<String>)>,
}

impl Args {
    pub fn parse(v: &[String]) -> Result<Args, String> {
        let mut rest = Vec::new();
        let mut flags = Vec::new();
        let mut i = 0;
        while i < v.len() {
            let a = &v[i];
            if a == "-" {
                rest.push(a.clone());
            } else if let Some((k, val)) = a.split_once('=').filter(|_| a.starts_with("--")) {
                if VALUE_FLAGS.contains(&k) {
                    flags.push((k.to_string(), Some(val.to_string())));
                } else if BOOL_FLAGS.contains(&k) {
                    return Err(format!("{k} does not take a value"));
                } else {
                    return Err(format!("unknown flag {k:?}\n\n{USAGE}"));
                }
            } else if VALUE_FLAGS.contains(&a.as_str()) {
                let val = v
                    .get(i + 1)
                    .ok_or_else(|| format!("{a} requires a value"))?;
                flags.push((a.clone(), Some(val.clone())));
                i += 1;
            } else if BOOL_FLAGS.contains(&a.as_str()) {
                flags.push((a.clone(), None));
            } else if a.starts_with('-') {
                return Err(format!("unknown flag {a:?}\n\n{USAGE}"));
            } else {
                rest.push(a.clone());
            }
            i += 1;
        }
        Ok(Args { rest, flags })
    }

    pub fn check_allowed(&self, cmd: &str, allowed: &[&str]) -> Result<(), String> {
        for (f, _) in &self.flags {
            if !allowed.contains(&f.as_str()) {
                return Err(format!("unknown flag {f:?} for `{cmd}`\n\n{USAGE}"));
            }
        }
        Ok(())
    }

    pub fn game(&self, cmd: &str) -> Result<&str, String> {
        self.rest
            .get(1)
            .map(String::as_str)
            .ok_or_else(|| format!("`{cmd}` needs a game\n\n{USAGE}"))
    }

    pub fn get(&self, k: &str) -> Option<&str> {
        self.flags
            .iter()
            .rev()
            .find(|(f, _)| f == k)
            .and_then(|(_, v)| v.as_deref())
    }

    pub fn has(&self, k: &str) -> bool {
        self.flags.iter().any(|(f, _)| f == k)
    }

    pub fn num<T: std::str::FromStr>(&self, k: &str) -> Result<Option<T>, String> {
        self.get(k)
            .map(|v| v.parse().map_err(|_| format!("{k}: not a number: {v}")))
            .transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn args_parsing_handles_flags_and_errors() {
        let a = Args::parse(&argv(&[
            "solve", "freecell", "--seed=3", "--seed", "5", "--json",
        ]))
        .unwrap();
        assert_eq!(a.rest, ["solve", "freecell"]);
        assert_eq!(a.get("--seed"), Some("5"));
        assert_eq!(a.num::<u64>("--seed").unwrap(), Some(5));
        assert!(a.has("--json"));
        assert!(!a.has("--verbose"));

        let bad = Args::parse(&argv(&["--seed", "nope"])).unwrap();
        assert!(bad
            .num::<u64>("--seed")
            .unwrap_err()
            .contains("not a number"));

        // Unknown flags, missing values, and values on bool flags are rejected.
        assert!(Args::parse(&argv(&["solve", "freecell", "--bogus"]))
            .unwrap_err()
            .contains("unknown flag"));
        assert!(Args::parse(&argv(&["solve", "freecell", "--seed"]))
            .unwrap_err()
            .contains("requires a value"));
        assert!(Args::parse(&argv(&["solve", "freecell", "--json=true"]))
            .unwrap_err()
            .contains("does not take a value"));
    }
}
