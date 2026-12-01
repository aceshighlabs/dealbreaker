#![no_main]

use std::sync::OnceLock;

use dealbreaker::{presets, solve, Game, Rules, SolveOptions, Step};
use libfuzzer_sys::fuzz_target;

fn preset_games() -> &'static [Game] {
    static GAMES: OnceLock<Vec<Game>> = OnceLock::new();
    GAMES.get_or_init(|| {
        vec![
            Game::new(presets::freecell()).expect("freecell preset compiles"),
            Game::new(presets::klondike1()).expect("klondike preset compiles"),
        ]
    })
}

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };

    // 1. Fuzz Rules::from_json -> Game::new -> deal -> legal_steps -> play_step -> bounded solve.
    if let Ok(rules) = Rules::from_json(text) {
        if let Ok(game) = Game::new(rules) {
            let mut state = game.deal(0);
            for _ in 0..4 {
                let steps = game.legal_steps(&state);
                let Some(step) = steps.first() else {
                    break;
                };
                if game.play_step(&mut state, step).is_err() {
                    break;
                }
            }
            let opts = SolveOptions::default().max_states(200);
            let _ = solve(&game, &state, &opts);
            let _ = game.state_from_json(text);
            let _ = game.hint_state_from_json(text);
        }
    }

    // 2. Fuzz state_from_json, hint_state_from_json, and Step deserialization against fixed games.
    for game in preset_games() {
        let _ = game.state_from_json(text);
        let _ = game.hint_state_from_json(text);
        if let Ok(step) = serde_json::from_str::<Step>(text) {
            let mut state = game.deal(1);
            let _ = game.play_step(&mut state, &step);
        }
    }
});
