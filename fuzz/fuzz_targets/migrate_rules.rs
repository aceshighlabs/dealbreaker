#![no_main]

use dealbreaker::rules::migrate::migrate_v1_json;
use dealbreaker::{Game, Rules};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return;
    };
    if let Ok(migrated) = migrate_v1_json(&value) {
        // Migration must be idempotent on any accepted JSON value.
        let again = migrate_v1_json(&migrated).expect("migrated JSON re-migrates cleanly");
        assert_eq!(migrated, again);

        if let Ok(rules) = serde_json::from_value::<Rules>(migrated) {
            let _ = Game::new(rules);
        }
    }
});
