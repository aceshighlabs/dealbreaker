function makeAbortError(reason, fallback = "The operation was aborted") {
  if (reason instanceof Error) return reason;
  const err = new Error(typeof reason === "string" ? reason : fallback);
  err.name = "AbortError";
  return err;
}

function splitCallOptions(options, callOptions) {
  let signal = callOptions?.signal;
  let timeoutMs = callOptions?.timeoutMs;
  let cleanOptions = options;
  if (options && typeof options === "object" && !Array.isArray(options)) {
    if (signal === undefined && options.signal !== undefined) {
      signal = options.signal;
    }
    if (timeoutMs === undefined && typeof options.timeout_ms === "number") {
      timeoutMs = options.timeout_ms;
    }
    if ("signal" in options) {
      const { signal: _ignored, ...rest } = options;
      cleanOptions = rest;
    }
  }
  return { cleanOptions, signal, timeoutMs };
}

export class WorkerSolver {
  #worker;
  #initSpec;
  #needsRespawn = false;
  #respawnPromise = null;
  #nextId = 1;
  #pending = new Map();
  #terminated = false;

  constructor(worker, initSpec = null) {
    this.#initSpec = initSpec;
    this.#attachWorker(worker);
  }

  #attachWorker(worker) {
    this.#worker = worker;
    this.#worker.onmessage = (event) => {
      const { id, ok, result, error } = event.data;
      const entry = this.#pending.get(id);
      if (!entry) return;
      this.#pending.delete(id);
      entry.cleanup();
      if (ok) entry.resolve(result);
      else entry.reject(new Error(error));
    };
    this.#worker.onerror = (event) => {
      const err = new Error(event.message || "Dealbreaker worker error");
      for (const entry of this.#pending.values()) {
        entry.cleanup();
        entry.reject(err);
      }
      this.#pending.clear();
    };
  }

  static #spawn() {
    return new Worker(new URL("./worker-runtime.js", import.meta.url), {
      type: "module",
    });
  }

  static async #create(method, args) {
    const worker = WorkerSolver.#spawn();
    const client = new WorkerSolver(worker, { method, args });
    try {
      await client.#postRaw(method, args);
      return client;
    } catch (err) {
      client.terminate();
      throw err;
    }
  }

  static fromPreset(id, wasmUrl) {
    return WorkerSolver.#create("initPreset", [id, wasmUrl]);
  }

  static fromPresetWith(id, patch, wasmUrl) {
    return WorkerSolver.#create("initPresetWith", [id, patch, wasmUrl]);
  }

  static fromRules(rules, wasmUrl) {
    return WorkerSolver.#create("initRules", [rules, wasmUrl]);
  }

  static async migrateRules(rules, wasmUrl) {
    const worker = WorkerSolver.#spawn();
    const client = new WorkerSolver(worker);
    try {
      return await client.#postRaw("migrateRules", [rules, wasmUrl]);
    } finally {
      client.terminate();
    }
  }

  async #ensureWorker() {
    if (this.#terminated) {
      throw new Error("WorkerSolver has been terminated");
    }
    if (!this.#needsRespawn) return;
    if (!this.#respawnPromise) {
      this.#respawnPromise = (async () => {
        const worker = WorkerSolver.#spawn();
        this.#attachWorker(worker);
        this.#needsRespawn = false;
        await this.#postRaw(this.#initSpec.method, this.#initSpec.args);
      })().finally(() => {
        this.#respawnPromise = null;
      });
    }
    await this.#respawnPromise;
  }

  #abortInFlight(err) {
    if (this.#worker) {
      this.#worker.terminate();
    }
    if (this.#initSpec) {
      this.#needsRespawn = true;
    } else {
      this.#terminated = true;
    }
    for (const entry of this.#pending.values()) {
      entry.cleanup();
      entry.reject(err);
    }
    this.#pending.clear();
  }

  #postRaw(method, args, { signal, timeoutMs } = {}) {
    if (this.#terminated) {
      return Promise.reject(new Error("WorkerSolver has been terminated"));
    }
    if (signal?.aborted) {
      return Promise.reject(makeAbortError(signal.reason));
    }
    const id = this.#nextId++;
    return new Promise((resolve, reject) => {
      let timer = null;
      const onAbort = () => {
        if (!this.#pending.has(id)) return;
        this.#abortInFlight(makeAbortError(signal.reason));
      };
      const cleanup = () => {
        if (timer !== null) {
          clearTimeout(timer);
          timer = null;
        }
        if (signal) {
          signal.removeEventListener("abort", onAbort);
        }
      };
      if (signal) {
        signal.addEventListener("abort", onAbort, { once: true });
      }
      if (typeof timeoutMs === "number" && timeoutMs >= 0) {
        timer = setTimeout(() => {
          if (!this.#pending.has(id)) return;
          const err = new Error(`Dealbreaker worker timed out after ${timeoutMs}ms`);
          err.name = "TimeoutError";
          this.#abortInFlight(err);
        }, timeoutMs);
      }
      this.#pending.set(id, { resolve, reject, cleanup });
      this.#worker.postMessage({ id, method, args });
    });
  }

  #call(method, args, callOpts) {
    if (callOpts?.signal?.aborted) {
      return Promise.reject(makeAbortError(callOpts.signal.reason));
    }
    if (!this.#needsRespawn) {
      return this.#postRaw(method, args, callOpts);
    }
    return this.#ensureWorker().then(() => this.#postRaw(method, args, callOpts));
  }

  rules() {
    return this.#call("rules", []);
  }

  deal(seed) {
    return this.#call("deal", [seed]);
  }

  dealMicrosoft(n) {
    return this.#call("dealMicrosoft", [n]);
  }

  dealOrdered(cards) {
    return this.#call("dealOrdered", [cards]);
  }

  validate(state) {
    return this.#call("validate", [state]);
  }

  solve(state, options, callOptions) {
    const { cleanOptions, signal, timeoutMs } = splitCallOptions(options, callOptions);
    return this.#call("solve", [state, cleanOptions], { signal, timeoutMs });
  }

  best(state, options, callOptions) {
    const { cleanOptions, signal, timeoutMs } = splitCallOptions(options, callOptions);
    return this.#call("best", [state, cleanOptions], { signal, timeoutMs });
  }

  score(state) {
    return this.#call("score", [state]);
  }

  hint(state, options, callOptions) {
    const { cleanOptions, signal, timeoutMs } = splitCallOptions(options, callOptions);
    return this.#call("hint", [state, cleanOptions], { signal, timeoutMs });
  }

  hints(state, options, callOptions) {
    const { cleanOptions, signal, timeoutMs } = splitCallOptions(options, callOptions);
    return this.#call("hints", [state, cleanOptions], { signal, timeoutMs });
  }

  grade(state, options, callOptions) {
    const { cleanOptions, signal, timeoutMs } = splitCallOptions(options, callOptions);
    return this.#call("grade", [state, cleanOptions], { signal, timeoutMs });
  }

  findDeal(options, callOptions) {
    const { cleanOptions, signal, timeoutMs } = splitCallOptions(options, callOptions);
    return this.#call("findDeal", [cleanOptions], { signal, timeoutMs });
  }

  safeSteps(state) {
    return this.#call("safeSteps", [state]);
  }

  autocomplete(state) {
    return this.#call("autocomplete", [state]);
  }

  describeStep(state, step) {
    return this.#call("describeStep", [state, step]);
  }

  describeSteps(state, steps) {
    return this.#call("describeSteps", [state, steps]);
  }

  lastWinnable(state, history, options, callOptions) {
    const { cleanOptions, signal, timeoutMs } = splitCallOptions(options, callOptions);
    return this.#call("lastWinnable", [state, history, cleanOptions], { signal, timeoutMs });
  }

  legalSteps(state) {
    return this.#call("legalSteps", [state]);
  }

  playStep(state, step) {
    return this.#call("playStep", [state, step]);
  }

  isWon(state) {
    return this.#call("isWon", [state]);
  }

  render(state) {
    return this.#call("render", [state]);
  }

  /** Terminate the worker immediately (also cancels any in-flight search). */
  terminate() {
    if (this.#terminated) return;
    this.#terminated = true;
    this.#needsRespawn = false;
    this.#worker.terminate();
    const err = new Error("WorkerSolver terminated");
    for (const entry of this.#pending.values()) {
      entry.cleanup();
      entry.reject(err);
    }
    this.#pending.clear();
  }

  [Symbol.dispose]() {
    this.terminate();
  }
}
