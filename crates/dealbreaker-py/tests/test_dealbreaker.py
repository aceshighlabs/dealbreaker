from concurrent.futures import ThreadPoolExecutor

import pytest

from dealbreaker import CancelToken, Solver, format_step, migrate_rules, presets


def test_presets_and_rules_roundtrip():
    items = presets()
    ids = {p["id"] for p in items}
    assert "freecell" in ids
    assert "klondike" in ids

    fc = Solver.from_preset("freecell")
    rules = fc.rules()
    assert rules["name"] == "FreeCell"

    fc2 = Solver(rules)
    assert fc2.rules() == rules


def test_freecell_solve_and_replay():
    fc = Solver.from_preset("freecell")
    deal = fc.deal_microsoft(1)
    fc.validate(deal)
    assert not fc.is_won(deal)
    assert fc.score(deal) is None
    assert len(fc.legal_steps(deal)) > 0

    res = fc.solve(deal, max_states=200_000)
    assert res["outcome"] == "solved"
    cur = deal
    for step in res["steps"]:
        cur = fc.play_step(cur, step)
    assert fc.is_won(cur)


def test_timeout_and_validation_errors():
    fc = Solver.from_preset("freecell")
    deal = fc.deal_microsoft(11982)
    res = fc.solve(deal, timeout_ms=0)
    assert res["outcome"] == "gave-up"
    assert res["states"] == 0

    with pytest.raises(ValueError):
        fc.validate({"piles": {}})

    with pytest.raises(ValueError):
        Solver.from_preset("does-not-exist")


def test_hint_and_scored_best():
    fc = Solver.from_preset("freecell")
    h = fc.hint(fc.deal_microsoft(5), samples=1)
    assert h is not None
    assert h["wins"] == 1

    ps = Solver.from_preset("poker-squares")
    pstate = ps.deal(1)
    assert ps.score(pstate) == 0
    best = ps.best(pstate, max_states=2_000)
    assert best["score"] > 0
    assert len(best["steps"]) > 0


def test_concurrent_threads_release_gil():
    fc = Solver.from_preset("freecell")
    deals = [fc.deal_microsoft(n) for n in (1, 2, 3, 4)]
    with ThreadPoolExecutor(max_workers=4) as pool:
        results = list(pool.map(lambda d: fc.solve(d, max_states=200_000), deals))
    assert all(r["outcome"] == "solved" for r in results)


def test_deal_ordered_and_json_string_inputs():
    import json

    fc = Solver.from_preset("freecell")
    cards = [
        f"{r}{s}"
        for s in ("C", "D", "H", "S")
        for r in ("A", "2", "3", "4", "5", "6", "7", "8", "9", "10", "J", "Q", "K")
    ]
    state = fc.deal_ordered(cards)
    fc.validate(state)
    fc.validate(json.dumps(state))

    with pytest.raises(ValueError):
        fc.deal_ordered(cards[:10])
    with pytest.raises(ValueError):
        fc.deal_ordered(["ZZ"])

    # Solver accepts raw JSON string rules as well as dicts.
    fc_from_str = Solver(json.dumps(fc.rules()))
    assert fc_from_str.deal(1) == fc.deal(1)


def test_options_strategies_and_error_paths():
    fc = Solver.from_preset("freecell")
    deal = fc.deal_microsoft(1)

    for strat in ("dfs", "best-first"):
        res = fc.solve(deal, max_states=200_000, strategy=strat, autoplay=False, shorten=False)
        assert res["outcome"] == "solved"

    with pytest.raises(ValueError):
        fc.solve(deal, strategy="bogus")
    with pytest.raises(ValueError):
        Solver("{not json")
    with pytest.raises(ValueError):
        fc.play_step(deal, {"type": "deal"})

    # deal_microsoft rejects non-52-card games.
    sp = Solver.from_preset("spider")
    with pytest.raises(ValueError):
        sp.deal_microsoft(1)


def test_hint_unknown_cards_and_none_on_tiny_budget():
    fc = Solver.from_preset("freecell")
    assert fc.hint(fc.deal_microsoft(1), max_states=1) is None

    kl = Solver.from_preset("klondike")
    state = kl.deal(2)
    for piles in state["piles"].values():
        for pile in piles:
            for i, card in enumerate(pile):
                if card.startswith("~"):
                    pile[i] = "~?" if i % 2 else "?"

    # Strict validate rejects "?", while hint accepts it.
    with pytest.raises(ValueError):
        kl.validate(state)
    h = kl.hint(state, samples=2, seed=1, max_states=5_000)
    assert h is None or isinstance(h["step"]["type"], str)


def test_cancel_token_and_render_and_format_step():
    fc = Solver.from_preset("freecell")
    deal = fc.deal_microsoft(11982)

    board = fc.render(deal)
    assert "tableau" in board
    assert "cell" in board

    step = fc.legal_steps(deal)[0]
    formatted = format_step(step)
    assert "->" in formatted

    tok = CancelToken()
    assert not tok.is_cancelled
    tok.cancel()
    assert tok.is_cancelled
    res = fc.solve(deal, cancel=tok)
    assert res["outcome"] == "gave-up"
    assert res["states"] == 0

    tok.reset()
    assert not tok.is_cancelled
    solved = fc.solve(fc.deal_microsoft(1), max_states=200_000, cancel=tok)
    assert solved["outcome"] == "solved"


def test_keyboard_interrupt_stops_search():
    import signal
    import threading
    import time

    fc = Solver.from_preset("freecell")
    deal = fc.deal_microsoft(11982)

    timer = threading.Timer(0.1, signal.raise_signal, args=(signal.SIGINT,))
    timer.start()
    t0 = time.monotonic()
    try:
        with pytest.raises(KeyboardInterrupt):
            fc.solve(deal, max_states=50_000_000)
    finally:
        timer.cancel()
    elapsed = time.monotonic() - t0
    assert elapsed < 3.0


def test_app_dev_apis():
    kl3 = Solver.from_preset_with("klondike", {"stock": {"count": 3}})
    assert kl3.rules()["stock"]["count"] == 3

    fc = Solver.from_preset("freecell")
    ms1 = fc.deal_microsoft(1)

    gr = fc.grade(ms1, options={"playouts": 4})
    assert gr["status"] == "solvable"
    assert gr["difficulty"] in ("easy", "medium", "hard")

    found = fc.find_deal(options={"start_seed": 1, "max_attempts": 5})
    assert found is not None
    assert found["seed"] == 1

    hr = fc.hints(fc.deal_microsoft(5), samples=1, max_candidates=3)
    assert hr["solved_samples"] == 1
    assert len(hr["candidates"]) >= 1

    assert isinstance(fc.safe_steps(ms1), list)
    ac = fc.autocomplete(ms1)
    assert ac["completes_game"] is False

    solved = fc.solve(ms1, max_states=200_000)
    steps = solved["steps"]
    desc = fc.describe_step(ms1, steps[0])
    assert len(desc["details"]["cards"]) >= 1
    assert len(desc["details"]["text"]) > 0
    descs = fc.describe_steps(ms1, steps[:2])
    assert len(descs) == 2

    lw = fc.last_winnable(ms1, steps[:3], max_states=200_000)
    assert lw["index"] == 3
    assert lw["undo_steps"] == 0


def test_migrate_rules_and_idempotence():
    import json

    v1 = {
        "name": "Migrated Mini",
        "pack": {"ranks": [1, 2], "suits": ["spades"]},
        "groups": [
            {"name": "stock", "kind": "stock"},
            {
                "name": "foundation",
                "kind": "foundation",
                "count": 1,
                "accept_when_stock_empty": True,
            },
            {"name": "tableau", "kind": "tableau", "count": 1},
        ],
        "stock": {"to": "tableau", "count": 1, "only_when_empty": True},
        "deal": [{"to": "tableau", "count": 1}, {"to": "stock", "rest": True, "face_up": False}],
    }

    v2 = migrate_rules(v1)
    assert "accept_when_stock_empty" not in v2["groups"][1]
    assert "only_when_empty" not in v2["stock"]
    assert v2["groups"][1]["can_accept_if"] == {"empty": "stock"}
    assert v2["stock"]["can_deal_if"] == {"empty": {"all_in": "tableau"}}

    # Accepts JSON string input and is idempotent on v2 rules.
    assert migrate_rules(json.dumps(v1)) == v2
    assert migrate_rules(v2) == v2

    solver = Solver(v2)
    state = solver.deal(1)
    assert len(state["piles"]["stock"][0]) == 1

    with pytest.raises(ValueError):
        migrate_rules("{not json")
    with pytest.raises(ValueError):
        migrate_rules("[]")
    with pytest.raises(ValueError):
        migrate_rules({"groups": [{"name": "t", "kind": "tableau", "accept_when_stock_empty": "yes"}]})


def test_v2_cond_rules_enforced():
    rules = {
        "name": "Cond Gate",
        "pack": {"ranks": [1, 2], "suits": ["spades"]},
        "groups": [
            {"name": "stock", "kind": "stock"},
            {
                "name": "foundation",
                "kind": "foundation",
                "count": 1,
                "empty": {"rank": 1},
                "build": {"by": "suit", "dir": "up"},
                "can_accept_if": {"empty": "stock"},
            },
            {"name": "tableau", "kind": "tableau", "count": 2, "empty": "none"},
        ],
        "stock": {"to": "tableau", "piles": [1], "count": 1},
        "deal": [
            {"to": "tableau", "piles": [0], "count": 1},
            {"to": "stock", "rest": True, "face_up": False},
        ],
    }

    solver = Solver(rules)
    assert solver.rules()["groups"][1]["can_accept_if"] == {"empty": "stock"}

    state = solver.deal_ordered(["AS", "2S"])
    # Before dealing the stock, foundation cannot accept AS (only deal is legal).
    steps = solver.legal_steps(state)
    assert steps == [{"type": "deal"}]

    after_deal = solver.play_step(state, {"type": "deal"})
    # Now stock is empty, so moving AS to foundation is legal and solves the game.
    res = solver.solve(after_deal, max_states=1_000)
    assert res["outcome"] == "solved"


def test_structured_rules_error_includes_json_pointer():
    bad_refill = {
        "name": "Bad Refill",
        "groups": [
            {
                "name": "tableau",
                "kind": "tableau",
                "count": 2,
                "refill_from": ["missing"],
            }
        ],
    }
    with pytest.raises(ValueError, match=r"invalid rules at /groups/0/refill_from/0:"):
        Solver(bad_refill)

    with pytest.raises(ValueError, match=r"invalid rules at /groups/0/count:"):
        Solver.from_preset_with("freecell", {"groups": [{"name": "cell", "kind": "cell", "count": 0}]})


def test_cancel_token_concurrent_and_across_methods():
    import threading
    import time

    fc = Solver.from_preset("freecell")
    hard = fc.deal_microsoft(11982)

    # Concurrent cancellation from another thread stops a long search quickly.
    tok = CancelToken()
    timer = threading.Timer(0.05, tok.cancel)
    timer.start()
    t0 = time.monotonic()
    try:
        res = fc.solve(hard, max_states=50_000_000, cancel=tok)
    finally:
        timer.cancel()
    elapsed = time.monotonic() - t0
    assert res["outcome"] == "gave-up"
    assert tok.is_cancelled
    assert elapsed < 3.0

    # Pre-cancelled token short-circuits other interruptible methods cleanly.
    ps = Solver.from_preset("poker-squares")
    pstate = ps.deal(1)
    best = ps.best(pstate, max_states=10_000, cancel=tok)
    assert best["states"] == 0
    assert not best["proven"]

    assert fc.hint(hard, samples=1, max_states=10_000, cancel=tok) is None
    hr = fc.hints(hard, samples=1, max_states=10_000, cancel=tok)
    assert hr["solved_samples"] == 0

    gr = fc.grade(hard, options={"playouts": 2}, cancel=tok)
    assert gr["status"] == "unknown"

    assert fc.find_deal(options={"start_seed": 1, "max_attempts": 10}, cancel=tok) is None

    ms1 = fc.deal_microsoft(1)
    steps = fc.legal_steps(ms1)
    lw = fc.last_winnable(ms1, steps[:1], max_states=10_000, cancel=tok)
    assert lw["states"] == 0

    tok.reset()
    assert not tok.is_cancelled
