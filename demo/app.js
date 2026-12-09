import { init, presets } from "dealbreaker";
import { WorkerSolver } from "dealbreaker/worker";

const SUIT_SYMBOL = { C: "♣", D: "♦", H: "♥", S: "♠" };
const RED_SUITS = new Set(["D", "H"]);

const $ = (id) => document.getElementById(id);
const elPreset = $("preset");
const elSeed = $("seed");
const elMsWrap = $("ms-wrap");
const elMsMode = $("ms-mode");
const elStatus = $("status");
const elBoard = $("board");
const elLegalTitle = $("legal-title");
const elLegalList = $("legal-list");
const elRulesEditor = $("rules-editor");
const elRulesError = $("rules-error");
const elPlayback = $("playback");
const elStepCounter = $("step-counter");
const elSpeed = $("speed");

const elAnimLayer = document.createElement("div");
elAnimLayer.className = "anim-layer";
document.body.appendChild(elAnimLayer);

const SPEED_STORAGE_KEY = "dealbreaker-demo-speed";
const SPEEDS = {
  slow: { duration: 460, pause: 140 },
  normal: { duration: 240, pause: 60 },
  fast: { duration: 130, pause: 25 },
  turbo: { duration: 65, pause: 10 },
  instant: { duration: 0, pause: 40 },
};

function getSpeed() {
  return SPEEDS[elSpeed?.value] || SPEEDS.normal;
}

const btnDeal = $("btn-deal");
const btnSolve = $("btn-solve");
const btnHint = $("btn-hint");
const btnCancel = $("btn-cancel");
const btnUndo = $("btn-undo");
const btnShare = $("btn-share");
const btnFirst = $("btn-first");
const btnPrev = $("btn-prev");
const btnPlay = $("btn-play");
const btnNext = $("btn-next");
const btnApplyRules = $("btn-apply-rules");
const btnResetRules = $("btn-reset-rules");

let worker = null;
let currentPreset = "freecell";
let isCustomRules = false;
let currentRules = null;
let state = null;
let legalSteps = [];
let history = [];
let selectedPile = null; // { group, index }
let hintedStep = null;
let busy = false;
let preserveAutoplayHash = false;

// Solution playback state
let playbackStates = [];
let playbackSteps = [];
let playbackIdx = 0;
let isPlaying = false;
let playLoopId = 0;
let sleepTimer = null;
let sleepResolve = null;
let activeAnim = null;

function setStatus(msg) {
  elStatus.textContent = msg;
}

function setBusy(on) {
  busy = on;
  btnSolve.disabled = on;
  btnHint.disabled = on;
  btnDeal.disabled = on;
  btnApplyRules.disabled = on;
  btnCancel.disabled = !on;
  btnUndo.disabled = on || history.length === 0;
}

function cancelActiveAnimation() {
  if (!activeAnim) return;
  const current = activeAnim;
  activeAnim = null;
  for (const anim of current.animations) {
    try {
      anim.cancel();
    } catch {
      // Ignore already-finished animations
    }
  }
  for (const el of current.hiddenEls) {
    el.classList.remove("anim-hidden");
  }
  for (const el of current.tempEls) {
    el.remove();
  }
  elAnimLayer.innerHTML = "";
}

function cancelSleep() {
  if (sleepTimer !== null) {
    clearTimeout(sleepTimer);
    sleepTimer = null;
  }
  if (sleepResolve) {
    const res = sleepResolve;
    sleepResolve = null;
    res();
  }
}

function sleep(ms, loopId) {
  return new Promise((resolve) => {
    if (!isPlaying || loopId !== playLoopId || ms <= 0) {
      resolve();
      return;
    }
    sleepResolve = resolve;
    sleepTimer = setTimeout(() => {
      sleepTimer = null;
      sleepResolve = null;
      resolve();
    }, ms);
  });
}

function stopPlayback(rerender = true) {
  playLoopId++;
  isPlaying = false;
  cancelSleep();
  cancelActiveAnimation();
  btnPlay.textContent = "▶ Play";
  if (rerender && playbackSteps.length > 0) {
    renderBoard();
  }
}

function clearPlayback() {
  stopPlayback(false);
  playbackStates = [];
  playbackSteps = [];
  playbackIdx = 0;
  elPlayback.classList.add("hidden");
}

function isScored() {
  return Boolean(currentRules && currentRules.score);
}

function formatStep(step) {
  if (step.type === "deal") return "deal";
  if (step.type === "redeal") return "redeal";
  if (step.type === "move") {
    const cnt = step.count > 1 ? ` (${step.count})` : "";
    return `${step.from.group} ${step.from.index + 1} → ${step.to.group} ${step.to.index + 1}${cnt}`;
  }
  if (step.type === "remove") {
    return "remove " + step.piles.map((p) => `${p.group} ${p.index + 1}`).join(" + ");
  }
  return JSON.stringify(step);
}

function samePile(a, b) {
  return a && b && a.group === b.group && a.index === b.index;
}

function sameStep(a, b) {
  return a && b && JSON.stringify(a) === JSON.stringify(b);
}

function maskFaceDown(st) {
  const piles = {};
  for (const [group, list] of Object.entries(st.piles)) {
    piles[group] = list.map((pile) =>
      pile.map((card) => (card.startsWith("~") ? "?" : card)),
    );
  }
  return { ...st, piles };
}

function parseCard(str) {
  const down = str.startsWith("~") || str === "?";
  const face = str.startsWith("~") ? str.slice(1) : str;
  if (down) return { down: true, text: "", suit: "", red: false, joker: false };
  if (face === "JK") return { down: false, text: "JK", suit: "★", red: false, joker: true };
  const suitChar = face.slice(-1);
  const rankRaw = face.slice(0, -1);
  const rank = rankRaw === "T" ? "10" : rankRaw;
  return {
    down: false,
    text: rank,
    suit: SUIT_SYMBOL[suitChar] || suitChar,
    red: RED_SUITS.has(suitChar),
    joker: false,
  };
}

function renderCardEl(cardStr, topPx, cardIndex) {
  const c = parseCard(cardStr);
  const div = document.createElement("div");
  div.className = "card" + (c.down ? " down" : c.joker ? " joker" : c.red ? " red" : "");
  div.style.top = `${topPx}px`;
  if (cardIndex !== undefined) {
    div.dataset.cardIndex = String(cardIndex);
  }
  if (!c.down) {
    const label = `${c.text}${c.suit}`;
    const top = document.createElement("span");
    top.textContent = label;
    const center = document.createElement("span");
    center.className = "card-center";
    center.textContent = c.suit;
    const bot = document.createElement("span");
    bot.className = "card-bot";
    bot.textContent = label;
    div.append(top, center, bot);
  }
  return div;
}

function pileKey(ref) {
  return `${ref.group}\0${ref.index}`;
}

function cardsOf(st, ref) {
  return st?.piles?.[ref.group]?.[ref.index] || [];
}

function captureBoardRects() {
  const piles = new Map();
  for (const pileEl of elBoard.querySelectorAll(".pile")) {
    const key = `${pileEl.dataset.group}\0${pileEl.dataset.index}`;
    const cards = new Map();
    let topCardRect = null;
    for (const cardEl of pileEl.querySelectorAll(".card")) {
      const rect = cardEl.getBoundingClientRect();
      const idx = Number(cardEl.dataset.cardIndex);
      if (!Number.isNaN(idx)) cards.set(idx, rect);
      topCardRect = rect;
    }
    piles.set(key, {
      pileRect: pileEl.getBoundingClientRect(),
      topCardRect,
      cards,
    });
  }
  return piles;
}

function lookupCardRect(snapshot, ref, cardIndex) {
  const entry = snapshot.get(pileKey(ref));
  if (!entry) return null;
  return entry.cards.get(cardIndex) || entry.topCardRect || entry.pileRect;
}

function computeStepAnimations(prevState, nextState, step, reverse) {
  const flights = [];
  const fadeouts = [];
  if (!prevState || !nextState || !step) return { flights, fadeouts };

  if (step.type === "move") {
    const from = reverse ? step.to : step.from;
    const to = reverse ? step.from : step.to;
    const prevFrom = cardsOf(prevState, from);
    const nextTo = cardsOf(nextState, to);
    const count = Math.min(step.count || 1, prevFrom.length, nextTo.length);
    for (let j = 0; j < count; j++) {
      const fromIdx = prevFrom.length - count + j;
      const toIdx = nextTo.length - count + j;
      flights.push({
        cardStr: nextTo[toIdx] || prevFrom[fromIdx],
        fromRef: from,
        fromIdx,
        toRef: to,
        toIdx,
        delayMs: 0,
      });
    }
    return { flights, fadeouts };
  }

  if (step.type === "pick") {
    if (!reverse) {
      const prevFrom = cardsOf(prevState, step.from);
      const nextTo = cardsOf(nextState, step.to);
      const fromIdx = Math.min(step.index, Math.max(0, prevFrom.length - 1));
      const toIdx = nextTo.length - 1;
      if (prevFrom.length > 0 && toIdx >= 0) {
        flights.push({
          cardStr: nextTo[toIdx] || prevFrom[fromIdx],
          fromRef: step.from,
          fromIdx,
          toRef: step.to,
          toIdx,
          delayMs: 0,
        });
      }
    } else {
      const prevFrom = cardsOf(prevState, step.to);
      const nextTo = cardsOf(nextState, step.from);
      const fromIdx = prevFrom.length - 1;
      const toIdx = Math.min(step.index, Math.max(0, nextTo.length - 1));
      if (fromIdx >= 0 && nextTo.length > 0) {
        flights.push({
          cardStr: nextTo[toIdx] || prevFrom[fromIdx],
          fromRef: step.to,
          fromIdx,
          toRef: step.from,
          toIdx,
          delayMs: 0,
        });
      }
    }
    return { flights, fadeouts };
  }

  if (step.type === "extract" || step.type === "deal_secondary") {
    const from = reverse ? step.to : step.from;
    const to = reverse ? step.from : step.to;
    const prevFrom = cardsOf(prevState, from);
    const prevTo = cardsOf(prevState, to);
    const nextTo = cardsOf(nextState, to);
    const moved = Math.max(1, nextTo.length - prevTo.length);
    const count = Math.min(moved, prevFrom.length, nextTo.length);
    for (let j = 0; j < count; j++) {
      const fromIdx = prevFrom.length - count + j;
      const toIdx = nextTo.length - count + j;
      flights.push({
        cardStr: nextTo[toIdx] || prevFrom[fromIdx],
        fromRef: from,
        fromIdx,
        toRef: to,
        toIdx,
        delayMs: 0,
      });
    }
    return { flights, fadeouts };
  }

  if (step.type === "remove") {
    if (!reverse) {
      for (const ref of step.piles || []) {
        const prevCards = cardsOf(prevState, ref);
        if (prevCards.length > 0) {
          fadeouts.push({
            cardStr: prevCards[prevCards.length - 1],
            fromRef: ref,
            fromIdx: prevCards.length - 1,
          });
        }
      }
    }
    return { flights, fadeouts };
  }

  // Generic diff for deal, redeal, and any other multi-pile transitions
  const sources = [];
  const dests = [];
  for (const grp of currentRules?.groups || []) {
    const prevGroup = prevState.piles?.[grp.name] || [];
    const nextGroup = nextState.piles?.[grp.name] || [];
    const len = Math.max(prevGroup.length, nextGroup.length);
    for (let i = 0; i < len; i++) {
      const prevCards = prevGroup[i] || [];
      const nextCards = nextGroup[i] || [];
      const delta = nextCards.length - prevCards.length;
      if (delta < 0) {
        sources.push({
          ref: { group: grp.name, index: i },
          lost: -delta,
          prevLen: prevCards.length,
        });
      } else if (delta > 0) {
        dests.push({
          ref: { group: grp.name, index: i },
          gained: delta,
          prevLen: prevCards.length,
          nextCards,
        });
      }
    }
  }

  if (sources.length > 0 && dests.length > 0) {
    const MAX_FLIGHTS = 12;
    let srcIdx = 0;
    let srcUsed = 0;
    let count = 0;
    for (let d = 0; d < dests.length && count < MAX_FLIGHTS; d++) {
      const dst = dests[d];
      for (let j = 0; j < dst.gained && count < MAX_FLIGHTS; j++) {
        while (srcIdx < sources.length - 1 && srcUsed >= sources[srcIdx].lost) {
          srcIdx++;
          srcUsed = 0;
        }
        const src = sources[srcIdx];
        const fromIdx = Math.max(0, src.prevLen - 1 - srcUsed);
        const toIdx = dst.prevLen + j;
        flights.push({
          cardStr: dst.nextCards[toIdx],
          fromRef: src.ref,
          fromIdx,
          toRef: dst.ref,
          toIdx,
          delayMs: dests.length > 1 ? Math.min(count * 16, 110) : 0,
        });
        srcUsed++;
        count++;
      }
    }
  }

  return { flights, fadeouts };
}

async function animateBoardTransition(prevState, nextState, step, reverse, durationMs, renderFn) {
  cancelActiveAnimation();
  if (durationMs <= 0 || !prevState || !step || typeof Element.prototype.animate !== "function") {
    renderFn();
    return;
  }

  const beforeRects = captureBoardRects();
  const { flights, fadeouts } = computeStepAnimations(prevState, nextState, step, reverse);
  renderFn();

  if (flights.length === 0 && fadeouts.length === 0) return;

  const afterRects = captureBoardRects();
  const animState = { animations: [], hiddenEls: [], tempEls: [] };
  const tempUnderAdded = new Set();

  for (const fl of flights) {
    const fromRect = lookupCardRect(beforeRects, fl.fromRef, fl.fromIdx);
    const toRect = lookupCardRect(afterRects, fl.toRef, fl.toIdx);
    if (!fromRect || !toRect) continue;

    const toPileEl = elBoard.querySelector(
      `.pile[data-group="${CSS.escape(fl.toRef.group)}"][data-index="${fl.toRef.index}"]`,
    );
    if (toPileEl) {
      const targetCardEl = toPileEl.querySelector(`.card[data-card-index="${fl.toIdx}"]`);
      if (targetCardEl) {
        targetCardEl.classList.add("anim-hidden");
        animState.hiddenEls.push(targetCardEl);
        const pKey = pileKey(fl.toRef);
        if (toPileEl.dataset.fan === "0" && !tempUnderAdded.has(pKey)) {
          tempUnderAdded.add(pKey);
          const prevDestCards = cardsOf(prevState, fl.toRef);
          if (prevDestCards.length > 0) {
            const under = renderCardEl(prevDestCards[prevDestCards.length - 1], 0);
            under.style.zIndex = "0";
            toPileEl.insertBefore(under, targetCardEl);
            animState.tempEls.push(under);
          }
        }
      }
    }

    const fly = renderCardEl(fl.cardStr, 0);
    fly.classList.add("flying-card");
    fly.style.width = `${fromRect.width}px`;
    fly.style.height = `${fromRect.height}px`;
    elAnimLayer.appendChild(fly);

    const midX = (fromRect.left + toRect.left) * 0.5;
    const midY = (fromRect.top + toRect.top) * 0.5;
    const stagger = flights.length > 1 ? Math.min(fl.delayMs, Math.floor(durationMs * 0.45)) : 0;
    const anim = fly.animate(
      [
        { transform: `translate3d(${fromRect.left}px, ${fromRect.top}px, 0) scale(1)` },
        { transform: `translate3d(${midX}px, ${midY}px, 0) scale(1.04)`, offset: 0.5 },
        { transform: `translate3d(${toRect.left}px, ${toRect.top}px, 0) scale(1)` },
      ],
      {
        duration: durationMs,
        delay: stagger,
        easing: "cubic-bezier(0.22, 1, 0.36, 1)",
        fill: "both",
      },
    );
    animState.animations.push(anim);
  }

  for (const fo of fadeouts) {
    const fromRect = lookupCardRect(beforeRects, fo.fromRef, fo.fromIdx);
    if (!fromRect) continue;
    const fly = renderCardEl(fo.cardStr, 0);
    fly.classList.add("flying-card");
    fly.style.width = `${fromRect.width}px`;
    fly.style.height = `${fromRect.height}px`;
    elAnimLayer.appendChild(fly);
    const anim = fly.animate(
      [
        { transform: `translate3d(${fromRect.left}px, ${fromRect.top}px, 0) scale(1)`, opacity: 1 },
        {
          transform: `translate3d(${fromRect.left}px, ${fromRect.top - 18}px, 0) scale(0.88)`,
          opacity: 0,
        },
      ],
      {
        duration: durationMs,
        easing: "ease-out",
        fill: "both",
      },
    );
    animState.animations.push(anim);
  }

  if (animState.animations.length === 0) return;

  activeAnim = animState;
  await Promise.all(animState.animations.map((a) => a.finished.catch(() => {})));
  if (activeAnim === animState) {
    cancelActiveAnimation();
  }
}

function targetsForSelected() {
  if (!selectedPile) return [];
  const out = [];
  for (const st of legalSteps) {
    if (st.type === "move" && samePile(st.from, selectedPile)) {
      out.push({ pile: st.to, step: st });
    } else if (st.type === "remove" && st.piles.length === 2) {
      if (samePile(st.piles[0], selectedPile)) out.push({ pile: st.piles[1], step: st });
      else if (samePile(st.piles[1], selectedPile)) out.push({ pile: st.piles[0], step: st });
    }
  }
  return out;
}

function pileIsSelectable(ref) {
  for (const st of legalSteps) {
    if (st.type === "move" && samePile(st.from, ref)) return true;
    if (st.type === "remove" && st.piles.some((p) => samePile(p, ref))) return true;
    if (
      (st.type === "deal" || st.type === "redeal") &&
      currentRules.groups.find((g) => g.name === ref.group)?.kind === "stock"
    ) {
      return true;
    }
  }
  return false;
}

function pileIsHinted(ref) {
  if (!hintedStep) return false;
  if (hintedStep.type === "move") {
    return samePile(hintedStep.from, ref) || samePile(hintedStep.to, ref);
  }
  if (hintedStep.type === "remove") {
    return hintedStep.piles.some((p) => samePile(p, ref));
  }
  if (hintedStep.type === "deal" || hintedStep.type === "redeal") {
    return currentRules.groups.find((g) => g.name === ref.group)?.kind === "stock";
  }
  return false;
}

async function onPileClick(ref) {
  if (busy) return;
  const grp = currentRules.groups.find((g) => g.name === ref.group);

  // Stock click -> deal / redeal directly
  if (grp?.kind === "stock") {
    const dealStep = legalSteps.find((s) => s.type === "deal" || s.type === "redeal");
    if (dealStep) {
      await applyUserStep(dealStep);
      return;
    }
  }

  // If a pile is selected and user clicked a valid target -> play it!
  if (selectedPile) {
    const matches = targetsForSelected().filter((t) => samePile(t.pile, ref));
    if (matches.length > 0) {
      // If multiple counts move from A -> B, pick the largest run (most intuitive).
      matches.sort((a, b) => (b.step.count || 0) - (a.step.count || 0));
      await applyUserStep(matches[0].step);
      return;
    }
    if (samePile(selectedPile, ref)) {
      selectedPile = null;
      renderBoard();
      return;
    }
  }

  // Single-pile removal (e.g. Pyramid King, Aces Up)
  const soloRemove = legalSteps.find(
    (s) => s.type === "remove" && s.piles.length === 1 && samePile(s.piles[0], ref),
  );
  if (soloRemove && !legalSteps.some((s) => s.type === "move" && samePile(s.from, ref))) {
    await applyUserStep(soloRemove);
    return;
  }

  // Otherwise select this pile if it has outgoing moves
  if (pileIsSelectable(ref)) {
    selectedPile = ref;
    renderBoard();
  } else {
    selectedPile = null;
    renderBoard();
  }
}

function renderGroup(grp) {
  const pilesData = state.piles[grp.name] || [];
  const wrap = document.createElement("div");
  wrap.className = "group";

  const lbl = document.createElement("div");
  lbl.className = "group-label";
  lbl.textContent = grp.name;
  wrap.appendChild(lbl);

  const pilesEl = document.createElement("div");
  const isGrid = Boolean(grp.columns);
  pilesEl.className = isGrid ? "piles grid" : "piles";
  if (isGrid) {
    pilesEl.style.gridTemplateColumns = `repeat(${grp.columns}, var(--card-w))`;
  }

  const fan = grp.kind === "tableau" && !isGrid;
  const targets = targetsForSelected();

  for (let i = 0; i < pilesData.length; i++) {
    const cards = pilesData[i];
    const ref = { group: grp.name, index: i };
    const pileEl = document.createElement("div");
    pileEl.className = "pile";
    pileEl.dataset.group = grp.name;
    pileEl.dataset.index = String(i);
    pileEl.dataset.fan = fan ? "1" : "0";
    if (samePile(selectedPile, ref)) pileEl.classList.add("selected");
    if (targets.some((t) => samePile(t.pile, ref))) pileEl.classList.add("target");
    if (pileIsHinted(ref)) pileEl.classList.add("hinted");
    if (pileIsSelectable(ref)) pileEl.classList.add("selectable");

    if (fan && cards.length > 0) {
      const stepDown = 10;
      const stepUp = 20;
      let y = 0;
      for (let k = 0; k < cards.length; k++) {
        pileEl.appendChild(renderCardEl(cards[k], y, k));
        if (k + 1 < cards.length) {
          y += cards[k].startsWith("~") ? stepDown : stepUp;
        }
      }
      pileEl.style.height = `calc(var(--card-h) + ${y}px)`;
    } else if (cards.length > 0) {
      pileEl.appendChild(renderCardEl(cards[cards.length - 1], 0, cards.length - 1));
      if (cards.length > 1) {
        const badge = document.createElement("span");
        badge.className = "pile-count";
        badge.textContent = String(cards.length);
        pileEl.appendChild(badge);
      }
    }

    pileEl.addEventListener("click", () => onPileClick(ref));
    pilesEl.appendChild(pileEl);
  }

  wrap.appendChild(pilesEl);
  return wrap;
}

function renderBoard() {
  elBoard.innerHTML = "";
  if (!state || !currentRules) return;

  const topKinds = new Set(["stock", "waste", "cell", "reserve", "foundation"]);
  const topGroups = currentRules.groups.filter((g) => topKinds.has(g.kind));
  const mainGroups = currentRules.groups.filter((g) => !topKinds.has(g.kind));

  if (topGroups.length > 0) {
    const row = document.createElement("div");
    row.className = "board-row";
    for (const g of topGroups) row.appendChild(renderGroup(g));
    elBoard.appendChild(row);
  }
  if (mainGroups.length > 0) {
    const row = document.createElement("div");
    row.className = "board-row";
    for (const g of mainGroups) row.appendChild(renderGroup(g));
    elBoard.appendChild(row);
  }

  // Legal moves chips
  elLegalTitle.textContent = `Legal moves (${legalSteps.length})`;
  elLegalList.innerHTML = "";
  for (const st of legalSteps) {
    const b = document.createElement("button");
    b.className = "move-chip" + (sameStep(st, hintedStep) ? " hinted" : "");
    b.textContent = formatStep(st);
    b.addEventListener("click", () => {
      if (!busy) applyUserStep(st);
    });
    elLegalList.appendChild(b);
  }
}

async function refreshStateMeta() {
  legalSteps = await worker.legalSteps(state);
  const won = await worker.isWon(state);
  const sc = await worker.score(state);
  btnUndo.disabled = busy || history.length === 0;
  renderBoard();
  if (won) {
    setStatus(sc !== null ? `Won! Final score: ${sc}` : "Won!");
  } else if (sc !== null) {
    setStatus(`Current score: ${sc} · ${legalSteps.length} legal moves`);
  }
}

async function applyUserStep(step) {
  clearPlayback();
  const prevState = state;
  history.push(prevState);
  selectedPile = null;
  hintedStep = null;
  const nextState = await worker.playStep(prevState, step);
  legalSteps = await worker.legalSteps(nextState);
  const won = await worker.isWon(nextState);
  const sc = await worker.score(nextState);
  btnUndo.disabled = busy || history.length === 0;
  await animateBoardTransition(prevState, nextState, step, false, getSpeed().duration, () => {
    state = nextState;
    renderBoard();
  });
  if (won) {
    setStatus(sc !== null ? `Won! Final score: ${sc}` : "Won!");
  } else if (sc !== null) {
    setStatus(`Current score: ${sc} · ${legalSteps.length} legal moves`);
  }
}

async function respawnWorker(fromCustomRules = false) {
  if (worker) worker.terminate();
  worker = fromCustomRules
    ? await WorkerSolver.fromRules(currentRules)
    : await WorkerSolver.fromPreset(currentPreset);
  currentRules = await worker.rules();
  elRulesEditor.value = JSON.stringify(currentRules, null, 2);
  btnSolve.textContent = isScored() ? "Best Score" : "Solve";
  elMsWrap.classList.toggle("hidden", currentPreset !== "freecell");
}

function toBase64Url(bytes) {
  let bin = "";
  for (let i = 0; i < bytes.length; i++) bin += String.fromCharCode(bytes[i]);
  return btoa(bin).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

function fromBase64Url(str) {
  const b64 = str.replace(/-/g, "+").replace(/_/g, "/");
  const pad = b64.length % 4 === 0 ? "" : "=".repeat(4 - (b64.length % 4));
  const bin = atob(b64 + pad);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

async function encodeRulesParam(rulesObj) {
  const bytes = new TextEncoder().encode(JSON.stringify(rulesObj));
  if (typeof CompressionStream === "function") {
    const cs = new CompressionStream("deflate-raw");
    const writer = cs.writable.getWriter();
    writer.write(bytes);
    writer.close();
    const compressed = new Uint8Array(await new Response(cs.readable).arrayBuffer());
    return "z:" + toBase64Url(compressed);
  }
  return "r:" + toBase64Url(bytes);
}

const MAX_RULES_BYTES = 512 * 1024;

async function readStreamWithLimit(readable, maxBytes) {
  const reader = readable.getReader();
  const chunks = [];
  let total = 0;
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      total += value.byteLength;
      if (total > maxBytes) {
        await reader.cancel();
        throw new Error(`Rules payload exceeds ${maxBytes} byte limit`);
      }
      chunks.push(value);
    }
  } finally {
    reader.releaseLock();
  }
  const out = new Uint8Array(total);
  let offset = 0;
  for (const chunk of chunks) {
    out.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return out;
}

async function decodeRulesParam(encoded) {
  if (encoded.startsWith("z:") && typeof DecompressionStream === "function") {
    const bytes = fromBase64Url(encoded.slice(2));
    if (bytes.byteLength > MAX_RULES_BYTES) {
      throw new Error(`Rules payload exceeds ${MAX_RULES_BYTES} byte limit`);
    }
    const ds = new DecompressionStream("deflate-raw");
    const writer = ds.writable.getWriter();
    const writePromise = writer.write(bytes).then(() => writer.close());
    const [decompressed] = await Promise.all([
      readStreamWithLimit(ds.readable, MAX_RULES_BYTES),
      writePromise.catch(() => {}),
    ]);
    return JSON.parse(new TextDecoder().decode(decompressed));
  }
  const payload = encoded.startsWith("r:") ? encoded.slice(2) : encoded;
  const bytes = fromBase64Url(payload);
  if (bytes.byteLength > MAX_RULES_BYTES) {
    throw new Error(`Rules payload exceeds ${MAX_RULES_BYTES} byte limit`);
  }
  return JSON.parse(new TextDecoder().decode(bytes));
}

async function syncUrlHash() {
  const params = new URLSearchParams();
  const seed = Math.max(1, Number.parseInt(elSeed.value, 10) || 1);
  if (isCustomRules && currentRules) {
    params.set("rules", await encodeRulesParam(currentRules));
    params.set("seed", String(seed));
  } else {
    params.set("game", currentPreset);
    params.set("seed", String(seed));
    if (currentPreset === "freecell") {
      params.set("ms", elMsMode.checked ? "1" : "0");
    }
  }
  if (preserveAutoplayHash) {
    params.set("autoplay", "1");
  }
  const next = "#" + params.toString();
  if (window.location.hash !== next) {
    window.history.replaceState(null, "", next);
  }
}

async function dealCurrent() {
  clearPlayback();
  history = [];
  selectedPile = null;
  hintedStep = null;
  const n = Math.max(1, Number.parseInt(elSeed.value, 10) || 1);
  elSeed.value = String(n);
  setBusy(true);
  try {
    state =
      !isCustomRules && currentPreset === "freecell" && elMsMode.checked
        ? await worker.dealMicrosoft(n)
        : await worker.deal(n);
    setStatus(`Dealt ${currentRules.name} #${n}`);
    await refreshStateMeta();
    await syncUrlHash();
  } finally {
    setBusy(false);
  }
}

async function loadPreset(id) {
  currentPreset = id;
  isCustomRules = false;
  elRulesError.textContent = "";
  setBusy(true);
  setStatus(`Loading ${id}…`);
  try {
    await respawnWorker(false);
    await dealCurrent();
  } finally {
    setBusy(false);
  }
}

async function runSolve() {
  clearPlayback();
  selectedPile = null;
  hintedStep = null;
  setBusy(true);
  const scored = isScored();
  setStatus(scored ? "Searching for highest score…" : "Solving in Web Worker…");
  const t0 = performance.now();
  let shouldAutoPlay = false;
  try {
    if (scored) {
      const r = await worker.best(state, { max_states: 250_000 });
      const ms = Math.round(performance.now() - t0);
      setStatus(
        `Best score: ${r.score}${r.proven ? " (proven)" : ""} · ${r.states.toLocaleString()} states · ${ms} ms`,
      );
      await setupPlayback(r.steps);
      shouldAutoPlay = r.steps && r.steps.length > 0;
    } else {
      const r = await worker.solve(state, { max_states: 500_000 });
      const ms = Math.round(performance.now() - t0);
      if (r.outcome === "solved") {
        setStatus(
          `Solved in ${r.steps.length} steps · ${r.states.toLocaleString()} states · ${ms} ms`,
        );
        await setupPlayback(r.steps);
        shouldAutoPlay = r.steps && r.steps.length > 0;
      } else if (r.outcome === "unsolvable") {
        setStatus(`Unsolvable (proven) · ${r.states.toLocaleString()} states · ${ms} ms`);
      } else {
        setStatus(`Gave up after ${r.states.toLocaleString()} states · ${ms} ms`);
      }
    }
  } catch (err) {
    if (err.message.includes("terminated")) {
      setStatus("Search cancelled.");
    } else {
      setStatus(`Error: ${err.message}`);
    }
  } finally {
    setBusy(false);
  }
  if (shouldAutoPlay) {
    void startPlayback();
  }
}

async function runHint() {
  clearPlayback();
  selectedPile = null;
  hintedStep = null;
  setBusy(true);
  setStatus("Computing fair hint (face-down cards masked as '?')…");
  const t0 = performance.now();
  try {
    const masked = maskFaceDown(state);
    const h = await worker.hint(masked, {
      samples: 12,
      solve: { max_states: 100_000 },
    });
    const ms = Math.round(performance.now() - t0);
    if (!h) {
      setStatus(`No winning hint found (${ms} ms)`);
    } else {
      hintedStep = h.step;
      const detail =
        h.score !== undefined
          ? `avg score ${h.score.toFixed(1)}`
          : `won ${h.wins}/${h.samples} guesses`;
      setStatus(`Hint: ${formatStep(h.step)} (${detail}, ${ms} ms)`);
      renderBoard();
    }
  } catch (err) {
    if (err.message.includes("terminated")) {
      setStatus("Hint cancelled.");
    } else {
      setStatus(`Error: ${err.message}`);
    }
  } finally {
    setBusy(false);
  }
}

async function setupPlayback(steps) {
  if (!steps || steps.length === 0) return;
  playbackSteps = steps;
  playbackStates = [state];
  let cur = state;
  for (const st of steps) {
    cur = await worker.playStep(cur, st);
    playbackStates.push(cur);
  }
  playbackIdx = 0;
  elPlayback.classList.remove("hidden");
  updatePlaybackView();
}

function updatePlaybackView() {
  state = playbackStates[playbackIdx];
  hintedStep = null;
  elStepCounter.textContent = `${playbackIdx} / ${playbackSteps.length}`;
  btnFirst.disabled = playbackIdx === 0;
  btnPrev.disabled = playbackIdx === 0;
  btnNext.disabled = playbackIdx >= playbackSteps.length;
  renderBoard();
}

async function transitionPlayback(fromIdx, toIdx, reverse, durationMs) {
  const prevState = playbackStates[fromIdx];
  const nextState = playbackStates[toIdx];
  const step = reverse ? playbackSteps[toIdx] : playbackSteps[fromIdx];
  playbackIdx = toIdx;
  await animateBoardTransition(prevState, nextState, step, reverse, durationMs, () => {
    updatePlaybackView();
  });
}

async function startPlayback() {
  if (playbackSteps.length === 0) return;
  if (playbackIdx >= playbackSteps.length) {
    playbackIdx = 0;
    updatePlaybackView();
  }
  isPlaying = true;
  btnPlay.textContent = "⏸ Pause";
  const loopId = ++playLoopId;

  while (isPlaying && loopId === playLoopId && playbackIdx < playbackSteps.length) {
    const speed = getSpeed();
    const fromIdx = playbackIdx;
    const toIdx = playbackIdx + 1;
    await transitionPlayback(fromIdx, toIdx, false, speed.duration);
    if (!isPlaying || loopId !== playLoopId) return;
    if (playbackIdx < playbackSteps.length && speed.pause > 0) {
      await sleep(speed.pause, loopId);
    }
  }

  if (loopId === playLoopId) {
    isPlaying = false;
    btnPlay.textContent = "▶ Play";
    updatePlaybackView();
  }
}

elPreset.addEventListener("change", () => loadPreset(elPreset.value));
elSpeed.addEventListener("change", () => {
  try {
    localStorage.setItem(SPEED_STORAGE_KEY, elSpeed.value);
  } catch {
    // Ignore storage errors
  }
});
btnDeal.addEventListener("click", () => dealCurrent());
btnSolve.addEventListener("click", () => runSolve());
btnHint.addEventListener("click", () => runHint());

btnCancel.addEventListener("click", async () => {
  if (!busy) return;
  setStatus("Cancelling…");
  await respawnWorker(true);
  setBusy(false);
  setStatus("Cancelled.");
});

btnUndo.addEventListener("click", async () => {
  if (busy || history.length === 0) return;
  clearPlayback();
  state = history.pop();
  selectedPile = null;
  hintedStep = null;
  await refreshStateMeta();
});

btnFirst.addEventListener("click", () => {
  stopPlayback();
  playbackIdx = 0;
  updatePlaybackView();
});

btnPrev.addEventListener("click", () => {
  stopPlayback();
  if (playbackIdx > 0) {
    void transitionPlayback(playbackIdx, playbackIdx - 1, true, getSpeed().duration);
  }
});

btnNext.addEventListener("click", () => {
  stopPlayback();
  if (playbackIdx < playbackSteps.length) {
    void transitionPlayback(playbackIdx, playbackIdx + 1, false, getSpeed().duration);
  }
});

btnPlay.addEventListener("click", () => {
  if (isPlaying) {
    stopPlayback();
    return;
  }
  void startPlayback();
});

btnApplyRules.addEventListener("click", async () => {
  elRulesError.textContent = "";
  setBusy(true);
  try {
    const parsed = JSON.parse(elRulesEditor.value);
    const nextWorker = await WorkerSolver.fromRules(parsed);
    if (worker) worker.terminate();
    worker = nextWorker;
    isCustomRules = true;
    currentRules = await worker.rules();
    btnSolve.textContent = isScored() ? "Best Score" : "Solve";
    elMsWrap.classList.add("hidden");
    await dealCurrent();
    setStatus(`Applied custom rules: ${currentRules.name}`);
  } catch (err) {
    elRulesError.textContent = err.message;
  } finally {
    setBusy(false);
  }
});

btnResetRules.addEventListener("click", () => loadPreset(currentPreset));

btnShare.addEventListener("click", async () => {
  await syncUrlHash();
  const url = window.location.href;
  try {
    await navigator.clipboard.writeText(url);
    setStatus("Copied shareable link to clipboard!");
  } catch {
    window.prompt("Copy shareable link:", url);
  }
});

function isTruthyFlag(val) {
  if (val === null) return false;
  const norm = val.trim().toLowerCase();
  return norm === "" || norm === "1" || norm === "true" || norm === "yes";
}

async function boot() {
  try {
    const queryParams = new URLSearchParams(window.location.search);
    const hashParams = new URLSearchParams(window.location.hash.replace(/^#/, ""));
    const getParam = (key) => (hashParams.has(key) ? hashParams.get(key) : queryParams.get(key));

    try {
      const savedSpeed = localStorage.getItem(SPEED_STORAGE_KEY);
      if (savedSpeed && SPEEDS[savedSpeed]) {
        elSpeed.value = savedSpeed;
      }
    } catch {
      // Ignore storage errors
    }

    const urlSpeed = getParam("speed");
    if (urlSpeed && SPEEDS[urlSpeed]) {
      elSpeed.value = urlSpeed;
    }

    const autoplay = isTruthyFlag(getParam("autoplay"));
    preserveAutoplayHash = isTruthyFlag(hashParams.get("autoplay"));

    await init();
    const list = presets();
    const hashGame = getParam("game");
    const hashSeed = getParam("seed");
    const hashMs = getParam("ms");
    const hashRules = getParam("rules");

    if (hashGame && list.some((p) => p.id === hashGame)) {
      currentPreset = hashGame;
    }
    if (hashSeed && Number.parseInt(hashSeed, 10) >= 1) {
      elSeed.value = String(Number.parseInt(hashSeed, 10));
    }
    if (hashMs === "0") {
      elMsMode.checked = false;
    } else if (hashMs === "1") {
      elMsMode.checked = true;
    }

    for (const p of list) {
      const opt = document.createElement("option");
      opt.value = p.id;
      opt.textContent = p.name;
      if (p.id === currentPreset) opt.selected = true;
      elPreset.appendChild(opt);
    }

    if (hashRules) {
      try {
        const parsed = await decodeRulesParam(hashRules);
        worker = await WorkerSolver.fromRules(parsed);
        isCustomRules = true;
        currentRules = await worker.rules();
        elRulesEditor.value = JSON.stringify(currentRules, null, 2);
        btnSolve.textContent = isScored() ? "Best Score" : "Solve";
        elMsWrap.classList.add("hidden");
        await dealCurrent();
        if (autoplay) {
          void runSolve();
        }
        return;
      } catch (err) {
        elRulesError.textContent = `Invalid shared rules in URL: ${err.message}`;
      }
    }

    await loadPreset(currentPreset);
    if (autoplay) {
      void runSolve();
    }
  } catch (err) {
    setStatus(`Failed to initialize WASM: ${err.message}`);
  }
}

boot();
