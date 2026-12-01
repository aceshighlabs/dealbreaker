// Compile-time TypeScript consumer check exercising the full public API of `dealbreaker`
// and `dealbreaker/worker` under `--strict --module nodenext`. Never executed at runtime.

import {
  init,
  presets,
  formatStep,
  migrateRules,
  Solver,
  type AutoComplete,
  type Cmp,
  type Cond,
  type DealGrade,
  type DescribeStepResult,
  type FindDealOptions,
  type FoundDeal,
  type GradeOptions,
  type Hint,
  type HintOptions,
  type HintReport,
  type LastWinnable,
  type MaxResult,
  type PresetInfo,
  type Rules,
  type RulesError,
  type RulesErrorKind,
  type SolveOptions,
  type SolveResult,
  type StateData,
  type Step,
  type StepDetails,
  type Target,
} from "../src/index.js";
import { WorkerSolver, type WorkerCallOptions } from "../src/worker.js";

export async function checkSyncApi(): Promise<void> {
  await init();

  const list: PresetInfo[] = presets();
  const id: string = list[0].id;

  const cmp: Cmp = "ge";
  const target: Target = { pile: { group: "foundation", pile: 0 } };
  const cond: Cond = {
    all: [
      { empty: "stock" },
      { not: { full: target } },
      { card_count: { target: { group: "tableau" }, cmp, n: 4 } },
      { pile_index: { cmp: "eq", n: 0 } },
      "latch",
    ],
  };

  const errKind: RulesErrorKind = "capacity_exceeded";
  const errSample: RulesError = { path: "/groups/0/can_accept_if", kind: errKind, message: "too deep" };
  void cond;
  void errSample;

  const migrated: Rules = migrateRules({ name: "v1-game", groups: [] });
  const fromObj = new Solver(migrated);
  fromObj.free();

  const patched = Solver.fromPresetWith(id, { search: { fast_share: 80 } });
  patched[Symbol.dispose]();

  const solver = Solver.fromPreset("freecell");
  const rules: Rules = solver.rules();
  void rules;

  const state: StateData = solver.deal(42);
  const aux: [number, number] | undefined = state.aux;
  void aux;

  const msState: StateData = solver.dealMicrosoft(1);
  const ordState: StateData = solver.dealOrdered(["AS", "2S"]);
  solver.validate(msState);
  void ordState;

  const solveOpts: SolveOptions = {
    max_states: 100_000,
    timeout_ms: 500,
    strategy: "auto",
    autoplay: true,
    shorten: true,
  };
  const solved: SolveResult = solver.solve(state, solveOpts);
  const best: MaxResult = solver.best(state, solveOpts);
  const sc: number | null = solver.score(state);
  void solved;
  void best;
  void sc;

  const hintOpts: HintOptions = { samples: 8, solve: solveOpts, seed: 1 };
  const h: Hint | null = solver.hint(state, hintOpts);
  const hs: HintReport = solver.hints(state, { ...hintOpts, max_candidates: 3 });
  void h;
  void hs;

  const gradeOpts: GradeOptions = { solve: solveOpts, playouts: 16 };
  const dg: DealGrade = solver.grade(state, gradeOpts);
  const findOpts: FindDealOptions = { start_seed: 1, max_attempts: 5, difficulty: "easy" };
  const found: FoundDeal | null = solver.findDeal(findOpts);
  void dg;
  void found;

  const safe: Step[] = solver.safeSteps(state);
  const ac: AutoComplete = solver.autocomplete(state);
  const legal: Step[] = solver.legalSteps(state);
  const step: Step = legal[0];
  const label: string = formatStep(step);
  const desc: DescribeStepResult = solver.describeStep(state, step);
  const descs: StepDetails[] = solver.describeSteps(state, [step]);
  const lw: LastWinnable = solver.lastWinnable(state, [step], solveOpts);
  const next: StateData = solver.playStep(state, step);
  const won: boolean = solver.isWon(next);
  const board: string = solver.render(next);
  void safe;
  void ac;
  void label;
  void desc;
  void descs;
  void lw;
  void won;
  void board;

  solver.free();
}

export async function checkWorkerApi(signal: AbortSignal): Promise<void> {
  const migrated: Rules = await WorkerSolver.migrateRules({ name: "v1" });
  const w = await WorkerSolver.fromRules(migrated);
  const callOpts: WorkerCallOptions = { signal, timeoutMs: 250 };

  const state: StateData = await w.deal(1);
  const res: SolveResult = await w.solve(state, { max_states: 10_000 }, callOpts);
  const legal: Step[] = await w.legalSteps(state);
  const next: StateData = await w.playStep(state, legal[0]);
  const won: boolean = await w.isWon(next);
  void res;
  void won;

  w.terminate();
  w[Symbol.dispose]();
}
