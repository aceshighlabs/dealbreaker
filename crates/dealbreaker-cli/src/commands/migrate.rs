//! `migrate-rules` subcommand: converts v1 rules JSON files to v2 format.

use crate::args::{Args, USAGE};
use crate::commands::read_input;

pub fn migrate_rules_cmd(a: &Args, cmd: &str) -> Result<(), String> {
    a.check_allowed(cmd, &["--in-place"])?;
    let path = a
        .rest
        .get(1)
        .map(String::as_str)
        .ok_or_else(|| format!("`{cmd}` needs an input JSON file\n\n{USAGE}"))?;
    if let Some(extra) = a.rest.get(2) {
        return Err(format!("unexpected extra argument {extra:?}\n\n{USAGE}"));
    }
    let in_place = a.has("--in-place");
    if in_place && path == "-" {
        return Err("--in-place cannot be used with stdin `-`".into());
    }

    let text = read_input(path)?;
    let v1: serde_json::Value = serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))?;
    let v2 =
        dealbreaker::rules::migrate::migrate_v1_json(&v1).map_err(|e| format!("{path}: {e}"))?;

    let mut out = serde_json::to_string_pretty(&v2).map_err(|e| e.to_string())?;
    out.push('\n');

    if in_place {
        std::fs::write(path, out).map_err(|e| format!("{path}: {e}"))?;
    } else {
        print!("{out}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    struct TempJson(PathBuf);

    impl TempJson {
        fn new(contents: &str) -> Self {
            let id = SEQ.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "dealbreaker_migrate_test_{}_{}.json",
                std::process::id(),
                id
            ));
            std::fs::write(&path, contents).unwrap();
            Self(path)
        }
    }

    impl Drop for TempJson {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    fn argv(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn migrate_rules_stdout_and_in_place() {
        let f = TempJson::new(
            r#"{"name":"T","groups":[{"name":"stock","kind":"stock"},{"name":"waste","kind":"waste"}],"stock":{"to":"waste","only_when_empty":true}}"#,
        );
        let p = f.0.to_str().unwrap();

        let a_stdout = Args::parse(&argv(&["migrate-rules", p])).unwrap();
        migrate_rules_cmd(&a_stdout, "migrate-rules").unwrap();
        assert!(std::fs::read_to_string(&f.0)
            .unwrap()
            .contains("only_when_empty"));

        let a_inplace = Args::parse(&argv(&["migrate-rules", p, "--in-place"])).unwrap();
        migrate_rules_cmd(&a_inplace, "migrate-rules").unwrap();
        let migrated = std::fs::read_to_string(&f.0).unwrap();
        assert!(!migrated.contains("only_when_empty"));
        assert!(migrated.contains("can_deal_if"));

        let a_stdin_inplace = Args::parse(&argv(&["migrate-rules", "-", "--in-place"])).unwrap();
        assert!(migrate_rules_cmd(&a_stdin_inplace, "migrate-rules").is_err());
    }
}
