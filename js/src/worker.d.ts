/// <reference lib="esnext.disposable" />

export * from "./types.js";

import type {
  AutoComplete,
  DealGrade,
  DescribeStepResult,
  FindDealOptions,
  FoundDeal,
  GradeOptions,
  Hint,
  HintOptions,
  HintReport,
  LastWinnable,
  MaxResult,
  Rules,
  SolveOptions,
  SolveResult,
  StateData,
  Step,
  StepDetails,
  WorkerCallOptions,
} from "./types.js";

/**
 * Runs a Dealbreaker `Solver` inside a dedicated Web Worker so searches never block the UI thread.
 * Passing an `AbortSignal` (or `timeout_ms`) cancels an in-flight search and transparently respawns
 * the worker on the next call. Call `terminate()` to permanently stop the worker.
 */
export class WorkerSolver {
  static fromPreset(id: string, wasmUrl?: URL | string): Promise<WorkerSolver>;
  static fromPresetWith(
    id: string,
    patch: Record<string, unknown> | string,
    wasmUrl?: URL | string,
  ): Promise<WorkerSolver>;
  static fromRules(rules: Rules | string, wasmUrl?: URL | string): Promise<WorkerSolver>;
  /** Migrate a v1 rules JSON object or string into v2 format inside a worker. */
  static migrateRules(rules: Record<string, unknown> | string, wasmUrl?: URL | string): Promise<Rules>;

  rules(): Promise<Rules>;
  deal(seed: number): Promise<StateData>;
  dealMicrosoft(n: number): Promise<StateData>;
  dealOrdered(cards: readonly string[] | string): Promise<StateData>;
  validate(state: StateData | string): Promise<void>;
  solve(
    state: StateData | string,
    options?: SolveOptions | string,
    callOptions?: WorkerCallOptions,
  ): Promise<SolveResult>;
  best(
    state: StateData | string,
    options?: SolveOptions | string,
    callOptions?: WorkerCallOptions,
  ): Promise<MaxResult>;
  score(state: StateData | string): Promise<number | null>;
  hint(
    state: StateData | string,
    options?: HintOptions | string,
    callOptions?: WorkerCallOptions,
  ): Promise<Hint | null>;
  hints(
    state: StateData | string,
    options?: HintOptions | string,
    callOptions?: WorkerCallOptions,
  ): Promise<HintReport>;
  grade(
    state: StateData | string,
    options?: GradeOptions | string,
    callOptions?: WorkerCallOptions,
  ): Promise<DealGrade>;
  findDeal(
    options?: FindDealOptions | string,
    callOptions?: WorkerCallOptions,
  ): Promise<FoundDeal | null>;
  safeSteps(state: StateData | string): Promise<Step[]>;
  autocomplete(state: StateData | string): Promise<AutoComplete>;
  describeStep(state: StateData | string, step: Step | string): Promise<DescribeStepResult>;
  describeSteps(state: StateData | string, steps: readonly Step[] | string): Promise<StepDetails[]>;
  lastWinnable(
    state: StateData | string,
    history: readonly Step[] | string,
    options?: SolveOptions | string,
    callOptions?: WorkerCallOptions,
  ): Promise<LastWinnable>;
  legalSteps(state: StateData | string): Promise<Step[]>;
  playStep(state: StateData | string, step: Step | string): Promise<StateData>;
  isWon(state: StateData | string): Promise<boolean>;
  render(state: StateData | string): Promise<string>;

  /** Terminate the worker immediately (also cancels any in-flight search). */
  terminate(): void;

  /** Alias for `terminate()` supporting explicit resource management (`using solver = ...`). */
  [Symbol.dispose](): void;
}
