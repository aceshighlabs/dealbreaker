import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import * as browserEntry from "../src/index.js";
import { WorkerSolver } from "../src/worker.js";

const wasmBytes = readFileSync(
  new URL("../wasm/dealbreaker_bg.wasm", import.meta.url),
);

// In-process Web Worker shim wired to ../src/worker-runtime.js so WorkerSolver
// and worker-runtime.js can be tested end-to-end under Node without a browser.
let activeClient = null;
const workerSelf = {
  onmessage: null,
  postMessage(data) {
    const client = activeClient;
    if (client && !client.terminated && typeof client.onmessage === "function") {
      queueMicrotask(() => {
        if (!client.terminated) client.onmessage({ data });
      });
    }
  },
};
globalThis.self = workerSelf;
await import("../src/worker-runtime.js");

class MockWorker {
  constructor() {
    this.onmessage = null;
    this.onerror = null;
    this.terminated = false;
    activeClient = this;
  }

  postMessage(data) {
    if (this.terminated) return;
    queueMicrotask(() => {
      if (!this.terminated && typeof workerSelf.onmessage === "function") {
        workerSelf.onmessage({ data });
      }
    });
  }

  terminate() {
    this.terminated = true;
    if (activeClient === this) activeClient = null;
  }
}

globalThis.Worker = MockWorker;

test("browser entrypoint rejects calls before init()", () => {
  assert.throws(() => browserEntry.presets(), /not initialized/);
  assert.throws(() => browserEntry.Solver.fromPreset("freecell"), /not initialized/);
});

test("WorkerSolver.fromPreset initializes runtime and runs full lifecycle", async () => {
  const ws = await WorkerSolver.fromPreset("freecell", wasmBytes);
  try {
    const rules = await ws.rules();
    assert.equal(rules.name, "FreeCell");

    const state = await ws.dealMicrosoft(1);
    await ws.validate(state);
    assert.equal(await ws.isWon(state), false);
    assert.equal(await ws.score(state), null);

    const legal = await ws.legalSteps(state);
    assert.ok(legal.length > 0);
    assert.ok((await ws.render(state)).includes("tableau"));

    const solved = await ws.solve(state, { max_states: 200_000 });
    assert.equal(solved.outcome, "solved");
    assert.ok(solved.steps.length > 0);

    const next = await ws.playStep(state, solved.steps[0]);
    assert.notDeepEqual(next, state);

    const h = await ws.hint(await ws.dealMicrosoft(5), { samples: 1 });
    assert.ok(h !== null);
    assert.equal(h.wins, 1);

    const hr = await ws.hints(await ws.dealMicrosoft(5), { samples: 1, max_candidates: 3 });
    assert.equal(hr.solved_samples, 1);
    assert.ok(hr.candidates.length >= 1);

    const gr = await ws.grade(state, { playouts: 4 });
    assert.equal(gr.status, "solvable");

    const found = await ws.findDeal({ start_seed: 1, max_attempts: 5 });
    assert.ok(found !== null);
    assert.equal(found.seed, 1);

    const ac = await ws.autocomplete(state);
    assert.equal(ac.completes_game, false);
    assert.ok(Array.isArray(await ws.safeSteps(state)));

    const desc = await ws.describeStep(state, solved.steps[0]);
    assert.ok(desc.details.cards.length >= 1);
    assert.ok(desc.details.text.length > 0);
    const descs = await ws.describeSteps(state, solved.steps.slice(0, 2));
    assert.equal(descs.length, 2);

    const lw = await ws.lastWinnable(state, solved.steps.slice(0, 3), { max_states: 200_000 });
    assert.equal(lw.index, 3);
    assert.equal(lw.undo_steps, 0);

    // Illegal step propagates worker error as a rejected Promise.
    await assert.rejects(() => ws.playStep(state, { type: "deal" }));
  } finally {
    ws.terminate();
  }
});

test("WorkerSolver.fromPresetWith patches preset rules and AbortSignal cancels + respawns", async () => {
  const ws = await WorkerSolver.fromPresetWith("klondike", { stock: { count: 3 } }, wasmBytes);
  try {
    const rules = await ws.rules();
    assert.equal(rules.stock.count, 3);

    // Pre-aborted signal rejects with AbortError without breaking subsequent calls.
    const ac = new AbortController();
    ac.abort();
    await assert.rejects(
      () => ws.solve(ws.deal(1), { max_states: 100 }, { signal: ac.signal }),
      (err) => err.name === "AbortError",
    );

    // In-flight abort terminates the worker and transparently respawns on the next call.
    const ac2 = new AbortController();
    const deal = await ws.deal(1);
    const pending = ws.solve(deal, { max_states: 10_000 }, { signal: ac2.signal });
    ac2.abort();
    await assert.rejects(pending, (err) => err.name === "AbortError");

    // Next call transparently respawns the worker and succeeds.
    const rulesAfter = await ws.rules();
    assert.equal(rulesAfter.stock.count, 3);
  } finally {
    ws.terminate();
  }
});

test("WorkerSolver.fromRules works with scored games and Symbol.dispose", async () => {
  const psSeed = await WorkerSolver.fromPreset("poker-squares", wasmBytes);
  const rules = await psSeed.rules();
  psSeed.terminate();

  const ws = await WorkerSolver.fromRules(rules, wasmBytes);
  try {
    const state = await ws.deal(1);
    assert.equal(await ws.score(state), 0);
    const best = await ws.best(state, { max_states: 5_000 });
    assert.ok(best.score > 0);
    assert.ok(best.steps.length > 0);
  } finally {
    ws[Symbol.dispose]();
  }

  await assert.rejects(() => ws.rules(), /terminated/);
});

test("WorkerSolver.fromPreset rejects and terminates on invalid preset", async () => {
  await assert.rejects(
    () => WorkerSolver.fromPreset("no-such-preset", wasmBytes),
    /no preset/,
  );
  assert.equal(activeClient, null);
});

test("WorkerSolver.terminate() rejects pending calls and onerror rejects all", async () => {
  // Custom slow/hanging mock worker to deterministically test terminate() and onerror.
  const hangingWorker = {
    onmessage: null,
    onerror: null,
    terminated: false,
    postMessage() {},
    terminate() {
      this.terminated = true;
    },
  };
  const client = new WorkerSolver(hangingWorker);
  const p1 = client.rules();
  const p2 = client.deal(1);
  client.terminate();
  assert.equal(hangingWorker.terminated, true);
  await assert.rejects(p1, /terminated/);
  await assert.rejects(p2, /terminated/);
  await assert.rejects(() => client.rules(), /terminated/);

  // Simulate worker crash via onerror.
  const crashingWorker = {
    onmessage: null,
    onerror: null,
    postMessage() {},
    terminate() {},
  };
  const crashClient = new WorkerSolver(crashingWorker);
  const cp = crashClient.rules();
  crashingWorker.onerror({ message: "worker crashed" });
  await assert.rejects(cp, /worker crashed/);
});

test("WorkerSolver.migrateRules and v2 Cond rules work end-to-end", async () => {
  const v1 = {
    name: "Worker Migrated",
    groups: [
      { name: "stock", kind: "stock" },
      { name: "waste", kind: "waste" },
      { name: "foundation", kind: "foundation", count: 4 },
      { name: "tableau", kind: "tableau", count: 1, accept_when_stock_empty: true },
    ],
    stock: { to: "waste", only_when_empty: true },
    deal: [
      { to: "tableau", count: 4 },
      { to: "stock", rest: true },
    ],
  };

  const v2 = await WorkerSolver.migrateRules(v1, wasmBytes);
  assert.deepEqual(v2.groups[3].can_accept_if, { empty: "stock" });
  assert.deepEqual(v2.stock.can_deal_if, { empty: { all_in: "waste" } });

  const ws = await WorkerSolver.fromRules(v2, wasmBytes);
  try {
    const compiled = await ws.rules();
    assert.equal(compiled.name, "Worker Migrated");
    assert.deepEqual(compiled.groups[3].can_accept_if, { empty: "stock" });
  } finally {
    ws.terminate();
  }

  await assert.rejects(
    () => WorkerSolver.migrateRules("{bad", wasmBytes),
    /expected|EOF|key/,
  );
});
