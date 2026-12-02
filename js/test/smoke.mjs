import test from "node:test";
import assert from "node:assert/strict";
import { init, presets, formatStep, migrateRules, Solver } from "../src/node.js";

test("init() is idempotent in Node", async () => {
  await init();
  await init();
});

test("presets() returns built-in games", () => {
  const list = presets();
  assert.ok(Array.isArray(list));
  assert.ok(list.length >= 39);
  assert.ok(list.some((p) => p.id === "freecell" && p.name === "FreeCell"));
  assert.ok(list.some((p) => p.id === "klondike"));
});

test("FreeCell Microsoft #1 solves and replays via playStep", () => {
  const fc = Solver.fromPreset("freecell");
  try {
    const state = fc.dealMicrosoft(1);
    assert.ok(state.piles.tableau.length === 8);
    fc.validate(state);
    assert.equal(fc.score(state), null);
    assert.equal(fc.isWon(state), false);

    const legal = fc.legalSteps(state);
    assert.ok(legal.length > 0);
    assert.ok(fc.render(state).includes("tableau"));
    assert.ok(formatStep(legal[0]).includes("->"));

    const result = fc.solve(state, { max_states: 200_000 });
    assert.equal(result.outcome, "solved");
    assert.ok(Array.isArray(result.steps) && result.steps.length > 0);

    let cur = state;
    for (const step of result.steps) {
      cur = fc.playStep(cur, step);
    }
    assert.equal(fc.isWon(cur), true);

    assert.throws(() => fc.playStep(state, { type: "deal" }));
  } finally {
    fc.free();
  }
});

test("Solver round-trips Rules object and accepts raw JSON strings", () => {
  const k1 = Solver.fromPreset("klondike");
  const rules = k1.rules();
  k1.free();

  const k2 = new Solver(rules);
  const k3 = new Solver(JSON.stringify(rules));
  try {
    const s2 = k2.deal(3);
    const s3 = k3.deal(3);
    assert.deepEqual(s2, s3);

    const h = k2.hint(s2, { samples: 4, seed: 1 });
    assert.ok(h !== null);
    assert.equal(h.samples, 4);
    assert.ok(typeof h.wins === "number");
    assert.ok(h.step && typeof h.step.type === "string");
  } finally {
    k2.free();
    k3.free();
  }
});

test("dealOrdered and validate handle valid and invalid inputs", () => {
  const fc = Solver.fromPreset("freecell");
  try {
    const suits = ["C", "D", "H", "S"];
    const ranks = ["A", "2", "3", "4", "5", "6", "7", "8", "9", "10", "J", "Q", "K"];
    const deck = [];
    for (const s of suits) {
      for (const r of ranks) deck.push(`${r}${s}`);
    }
    const state = fc.dealOrdered(deck);
    fc.validate(state);

    // Invalid deck (missing cards) throws
    assert.throws(() => fc.dealOrdered(deck.slice(0, 10)));

    // Invalid state (missing a card) throws
    const bad = structuredClone(state);
    bad.piles.tableau[0].pop();
    assert.throws(() => fc.validate(bad));
  } finally {
    fc.free();
  }
});

test("Scored games (Poker Squares & Cribbage Squares) best() and score()", () => {
  for (const id of ["poker-squares", "cribbage-squares"]) {
    const solver = Solver.fromPreset(id);
    try {
      const state = solver.deal(1);
      const best = solver.best(state, { max_states: 20_000 });
      assert.ok(best.score > 0);
      let cur = state;
      for (const step of best.steps) {
        cur = solver.playStep(cur, step);
      }
      assert.equal(solver.score(cur), best.score);
    } finally {
      solver.free();
    }
  }
});

test("Error paths, gave-up/unsolvable, unknown '?' hint cards, and Symbol.dispose", () => {
  assert.throws(() => Solver.fromPreset("does-not-exist"));
  assert.throws(() => new Solver("{not json"));

  const fc = Solver.fromPreset("freecell");
  try {
    const deal = fc.dealMicrosoft(11982);
    const gaveUp = fc.solve(deal, { max_states: 1 });
    assert.equal(gaveUp.outcome, "gave-up");

    const unsolvable = fc.solve(deal, { max_states: 5_000_000 });
    assert.equal(unsolvable.outcome, "unsolvable");

    // Invalid options JSON throws.
    assert.throws(() => fc.solve(deal, "{bad"));
  } finally {
    fc[Symbol.dispose]();
    // Double free is a safe no-op.
    fc.free();
  }

  // dealMicrosoft rejects non-52-card games (Spider uses 2 decks).
  const sp = Solver.fromPreset("spider");
  try {
    assert.throws(() => sp.dealMicrosoft(1));
  } finally {
    sp.free();
  }

  // hint() accepts "?" placeholders for face-down cards.
  const kl = Solver.fromPreset("klondike");
  try {
    const state = kl.deal(2);
    for (const piles of Object.values(state.piles)) {
      for (const pile of piles) {
        for (let i = 0; i < pile.length; i++) {
          if (pile[i].startsWith("~")) pile[i] = "?";
        }
      }
    }
    // Strict validate rejects "?", while hint accepts it.
    assert.throws(() => kl.validate(state));
    const h = kl.hint(state, { samples: 2, seed: 1, solve: { max_states: 5_000 } });
    assert.ok(h === null || typeof h.step?.type === "string");
  } finally {
    kl.free();
  }
});

test("migrateRules, v2 Cond rules, structured RulesError, and WASM timeout_ms", () => {
  const v1 = {
    name: "Migrated Test",
    groups: [
      { name: "stock", kind: "stock" },
      { name: "waste", kind: "waste" },
      {
        name: "foundation",
        kind: "foundation",
        count: 4,
        accept_when_stock_empty: true,
      },
      {
        name: "tableau",
        kind: "tableau",
        count: 4,
        moves_when_any_empty: "waste",
      },
    ],
    stock: { to: "waste", only_when_empty: true },
    deal: [
      { to: "tableau", count: 4 },
      { to: "stock", rest: true },
    ],
  };

  // Legacy v1 fields are rejected by v2 Solver constructor.
  assert.throws(() => new Solver(v1));

  // migrateRules accepts both objects and JSON strings and is idempotent.
  const v2 = migrateRules(v1);
  assert.deepEqual(v2.groups[2].can_accept_if, { empty: "stock" });
  assert.deepEqual(v2.groups[3].can_leave_if, { empty: { any_in: "waste" } });
  assert.deepEqual(v2.stock.can_deal_if, { empty: { all_in: "waste" } });
  assert.deepEqual(migrateRules(JSON.stringify(v2)), v2);

  const migratedSolver = new Solver(v2);
  migratedSolver.free();

  // Direct v2 Cond rules compile and run cleanly.
  const condSolver = new Solver({
    name: "Cond Gate",
    pack: { suits: ["spades"], ranks: [1, 2] },
    groups: [
      { name: "cell", kind: "cell", count: 1 },
      {
        name: "foundation",
        kind: "foundation",
        count: 1,
        can_accept_if: { empty: { all_in: "cell" } },
      },
      { name: "tableau", kind: "tableau", count: 1 },
    ],
    deal: [
      { to: "cell", count: 1 },
      { to: "tableau", count: 1 },
    ],
  });
  try {
    const blocked = { piles: { cell: [["AS"]], foundation: [[]], tableau: [["2S"]] } };
    const legal = condSolver.legalSteps(blocked);
    assert.ok(legal.every((s) => s.type !== "move" || s.to.group !== "foundation"));

    const ready = { piles: { cell: [[]], foundation: [[]], tableau: [["2S", "AS"]] } };
    assert.equal(condSolver.solve(ready, { max_states: 100 }).outcome, "solved");
  } finally {
    condSolver.free();
  }

  // Structured RulesError includes RFC 6901 pointer path.
  assert.throws(
    () =>
      new Solver({
        name: "Bad Refill",
        groups: [{ name: "tableau", kind: "tableau", refill_from: "nope" }],
      }),
    /\/groups\/0\/refill_from\/0/,
  );

  // WASM wall-clock timeout_ms stops all search endpoints cleanly without panicking.
  const fc = Solver.fromPreset("freecell");
  try {
    const deal = fc.dealMicrosoft(1);
    const timedOut = fc.solve(deal, { timeout_ms: 0, max_states: 200_000 });
    assert.equal(timedOut.outcome, "gave-up");
    assert.equal(timedOut.states, 0);

    const h0 = fc.hint(deal, {
      samples: 1,
      solve: { timeout_ms: 0, max_states: 200_000 },
    });
    assert.equal(h0, null);

    const hr0 = fc.hints(deal, {
      samples: 1,
      solve: { timeout_ms: 0, max_states: 200_000 },
    });
    assert.equal(hr0.gave_up_samples, 1);
    assert.equal(hr0.solved_samples, 0);

    const g0 = fc.grade(deal, {
      playouts: 0,
      solve: { timeout_ms: 0, max_states: 200_000 },
    });
    assert.equal(g0.status, "unknown");
    assert.equal(g0.states, 0);

    const fd0 = fc.findDeal({
      start_seed: 1,
      max_attempts: 2,
      grade: { solve: { timeout_ms: 0, max_states: 200_000 } },
    });
    assert.equal(fd0, null);

    const lw0 = fc.lastWinnable(deal, [], { timeout_ms: 0, max_states: 200_000 });
    assert.equal(lw0.index, undefined);
    assert.equal(lw0.states, 0);
  } finally {
    fc.free();
  }

  const ps = Solver.fromPreset("poker-squares");
  try {
    const pstate = ps.deal(1);
    const b0 = ps.best(pstate, { timeout_ms: 0, max_states: 5_000 });
    assert.equal(b0.proven, false);
    assert.equal(b0.states, 0);
  } finally {
    ps.free();
  }
});
