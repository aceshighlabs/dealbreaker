"""Dealbreaker: fast data-driven patience (solitaire) solver."""

from __future__ import annotations

import json
from typing import Any, Literal, Mapping, Sequence, TypedDict, cast

from ._dealbreaker import CancelToken, _Solver, format_step_json, migrate_rules_json, presets_json

__all__ = [
    "AutoComplete",
    "CancelToken",
    "DealGrade",
    "DealStep",
    "DescribeStepResult",
    "Difficulty",
    "FlippedCard",
    "FoundDeal",
    "HintReport",
    "HintResult",
    "LastWinnable",
    "MaxResult",
    "MoveStep",
    "PileRef",
    "PresetInfo",
    "RedealStep",
    "RemoveStep",
    "SolveResult",
    "Solver",
    "StateData",
    "Step",
    "StepDetails",
    "format_step",
    "migrate_rules",
    "presets",
]


class PresetInfo(TypedDict):
    """Metadata for a built-in game preset."""

    id: str
    name: str


class PileRef(TypedDict):
    """Reference to a single pile by group name and 0-based index."""

    group: str
    index: int


MoveStep = TypedDict(
    "MoveStep",
    {
        "type": Literal["move"],
        "from": PileRef,
        "to": PileRef,
        "count": int,
    },
)

DealStep = TypedDict("DealStep", {"type": Literal["deal"]})
RedealStep = TypedDict("RedealStep", {"type": Literal["redeal"]})
RemoveStep = TypedDict("RemoveStep", {"type": Literal["remove"], "piles": list[PileRef]})

Step = MoveStep | DealStep | RedealStep | RemoveStep


class _StateDataOptional(TypedDict, total=False):
    redeals_used: int
    base_rank: int
    seed: int
    aux: list[int]


class StateData(_StateDataOptional):
    """Serializable game position."""

    piles: dict[str, list[list[str]]]


class _SolveResultOptional(TypedDict, total=False):
    steps: list[Step]


class SolveResult(_SolveResultOptional):
    """Result returned by :meth:`Solver.solve`."""

    outcome: Literal["solved", "unsolvable", "gave-up"]
    states: int


class MaxResult(TypedDict):
    """Result returned by :meth:`Solver.best`."""

    score: int
    proven: bool
    states: int
    steps: list[Step]


class _HintResultOptional(TypedDict, total=False):
    score: float


class HintResult(_HintResultOptional):
    """Result returned by :meth:`Solver.hint`."""

    step: Step
    wins: int
    samples: int


class HintReport(TypedDict):
    """Result returned by :meth:`Solver.hints`."""

    candidates: list[HintResult]
    samples: int
    solved_samples: int
    unsolvable_samples: int
    gave_up_samples: int


Difficulty = Literal["easy", "medium", "hard"]


class _DealGradeOptional(TypedDict, total=False):
    difficulty: Difficulty
    score: float
    playout_win_rate: float
    playout_wins: int
    playouts: int
    steps: int


class DealGrade(_DealGradeOptional):
    """Result returned by :meth:`Solver.grade`."""

    status: Literal["solvable", "unsolvable", "unknown"]
    states: int


class _FoundDealOptional(TypedDict, total=False):
    grade: DealGrade
    steps: list[Step]


class FoundDeal(_FoundDealOptional):
    """Result returned by :meth:`Solver.find_deal`."""

    seed: int
    state: StateData
    attempts: int


class AutoComplete(TypedDict):
    """Result returned by :meth:`Solver.autocomplete`."""

    completes_game: bool
    steps: list[Step]


class FlippedCard(TypedDict):
    """A card turned face-up as a consequence of a step."""

    pile: PileRef
    card: str


class _StepDetailsOptional(TypedDict, total=False):
    cards: list[str]
    onto: str
    flipped: list[FlippedCard]


class StepDetails(_StepDetailsOptional):
    """Rich player-visible details for a single step."""

    step: Step
    text: str


class DescribeStepResult(TypedDict):
    """Result returned by :meth:`Solver.describe_step`."""

    details: StepDetails
    state: StateData


class _LastWinnableOptional(TypedDict, total=False):
    index: int
    undo_steps: int


class LastWinnable(_LastWinnableOptional):
    """Result returned by :meth:`Solver.last_winnable`."""

    states: int


def _as_json(value: Mapping[str, Any] | str) -> str:
    return value if isinstance(value, str) else json.dumps(value)


def presets() -> list[PresetInfo]:
    """Return all built-in game presets as ``[{"id": ..., "name": ...}, ...]``."""
    return cast(list[PresetInfo], json.loads(presets_json()))


def format_step(step: Step | Mapping[str, Any] | str) -> str:
    """Format a step dict or JSON string as human-readable text (e.g. ``"tableau 4 -> cell 1"``)."""
    return format_step_json(_as_json(step))


def migrate_rules(rules: Mapping[str, Any] | str) -> dict[str, Any]:
    """Migrate v1 rules JSON or dict into v2 format using ``Cond`` hooks."""
    return cast(dict[str, Any], json.loads(migrate_rules_json(_as_json(rules))))


class Solver:
    """Compiled solitaire game rules. Create once and reuse across many deals.

    Long-running searches (``solve``, ``best``, ``hint``) release the Python GIL so
    multiple threads can search concurrently, and respond to ``Ctrl-C``
    (``KeyboardInterrupt``) in interactive sessions and notebooks.
    """

    def __init__(self, rules: Mapping[str, Any] | str) -> None:
        """Compile a solver from v2 rules JSON or a dictionary.

        Raises ``ValueError`` on invalid JSON or invalid rules; rules validation errors
        include an RFC 6901 JSON Pointer path when applicable (e.g.
        ``"invalid rules at /groups/0/count: ..."``). Use :func:`migrate_rules` to
        convert v1 rules dictionaries first.
        """
        self._inner = _Solver(_as_json(rules))

    @classmethod
    def from_preset(cls, preset_id: str) -> Solver:
        """Create a solver from a built-in preset id (see :func:`presets`)."""
        obj = cls.__new__(cls)
        obj._inner = _Solver.from_preset(preset_id)
        return obj

    @classmethod
    def from_preset_with(cls, preset_id: str, patch: Mapping[str, Any] | str) -> Solver:
        """Create a solver from a built-in preset with an RFC 7396 JSON Merge Patch applied."""
        obj = cls.__new__(cls)
        obj._inner = _Solver.from_preset_with(preset_id, _as_json(patch))
        return obj

    def rules(self) -> dict[str, Any]:
        """Return this game's rules as a dictionary."""
        return cast(dict[str, Any], json.loads(self._inner.rules_json()))

    def deal(self, seed: int = 1) -> StateData:
        """Deal a seeded position."""
        return cast(StateData, json.loads(self._inner.deal_json(seed)))

    def deal_microsoft(self, n: int) -> StateData:
        """Deal Microsoft FreeCell deal ``n`` (for FreeCell-layout games)."""
        return cast(StateData, json.loads(self._inner.deal_microsoft_json(n)))

    def deal_ordered(self, cards: Sequence[str]) -> StateData:
        """Deal from an explicit list of card strings (e.g. ``["AS", "2S", ...]``)."""
        return cast(StateData, json.loads(self._inner.deal_ordered_json(list(cards))))

    def validate(self, state: StateData | Mapping[str, Any] | str) -> None:
        """Validate a position against this game's pack and pile capacities."""
        self._inner.validate_json(_as_json(state))

    def solve(
        self,
        state: StateData | Mapping[str, Any] | str,
        *,
        max_states: int = 2_000_000,
        strategy: Literal["auto", "depth_first", "depth-first", "dfs", "best_first", "best-first", "bfs"] = "auto",
        timeout_ms: int | None = None,
        autoplay: bool = True,
        shorten: bool = True,
        cancel: CancelToken | None = None,
    ) -> SolveResult:
        """Search for a winning line or prove unsolvability. Releases the GIL."""
        return cast(
            SolveResult,
            json.loads(
                self._inner.solve_json(
                    _as_json(state),
                    max_states=max_states,
                    strategy=strategy,
                    timeout_ms=timeout_ms,
                    autoplay=autoplay,
                    shorten=shorten,
                    cancel=cancel,
                )
            ),
        )

    def best(
        self,
        state: StateData | Mapping[str, Any] | str,
        *,
        max_states: int = 2_000_000,
        strategy: Literal["auto", "depth_first", "depth-first", "dfs", "best_first", "best-first", "bfs"] = "auto",
        timeout_ms: int | None = None,
        cancel: CancelToken | None = None,
    ) -> MaxResult:
        """Find the highest-scoring line in a points game. Releases the GIL."""
        return cast(
            MaxResult,
            json.loads(
                self._inner.best_json(
                    _as_json(state),
                    max_states=max_states,
                    strategy=strategy,
                    timeout_ms=timeout_ms,
                    cancel=cancel,
                )
            ),
        )

    def hint(
        self,
        state: StateData | Mapping[str, Any] | str,
        *,
        samples: int = 16,
        seed: int = 0,
        max_states: int = 100_000,
        strategy: Literal["auto", "depth_first", "depth-first", "dfs", "best_first", "best-first", "bfs"] = "auto",
        timeout_ms: int | None = None,
        autoplay: bool = True,
        shorten: bool = True,
        cancel: CancelToken | None = None,
    ) -> HintResult | None:
        """Suggest a next step without peeking at face-down cards. Releases the GIL."""
        return cast(
            HintResult | None,
            json.loads(
                self._inner.hint_json(
                    _as_json(state),
                    samples=samples,
                    seed=seed,
                    max_states=max_states,
                    strategy=strategy,
                    timeout_ms=timeout_ms,
                    autoplay=autoplay,
                    shorten=shorten,
                    cancel=cancel,
                )
            ),
        )

    def hints(
        self,
        state: StateData | Mapping[str, Any] | str,
        *,
        samples: int = 16,
        seed: int = 0,
        max_candidates: int = 3,
        max_states: int = 100_000,
        strategy: Literal["auto", "depth_first", "depth-first", "dfs", "best_first", "best-first", "bfs"] = "auto",
        timeout_ms: int | None = None,
        autoplay: bool = True,
        shorten: bool = True,
        cancel: CancelToken | None = None,
    ) -> HintReport:
        """Suggest ranked next steps without peeking at face-down cards. Releases the GIL."""
        return cast(
            HintReport,
            json.loads(
                self._inner.hints_json(
                    _as_json(state),
                    samples=samples,
                    seed=seed,
                    max_candidates=max_candidates,
                    max_states=max_states,
                    strategy=strategy,
                    timeout_ms=timeout_ms,
                    autoplay=autoplay,
                    shorten=shorten,
                    cancel=cancel,
                )
            ),
        )

    def grade(
        self,
        state: StateData | Mapping[str, Any] | str,
        *,
        options: Mapping[str, Any] | str | None = None,
        cancel: CancelToken | None = None,
    ) -> DealGrade:
        """Grade a single deal's solvability and difficulty. Releases the GIL."""
        opts_json = None if options is None else _as_json(options)
        return cast(
            DealGrade,
            json.loads(self._inner.grade_json(_as_json(state), options_json=opts_json, cancel=cancel)),
        )

    def find_deal(
        self,
        *,
        options: Mapping[str, Any] | str | None = None,
        cancel: CancelToken | None = None,
    ) -> FoundDeal | None:
        """Search sequentially for a solvable (or difficulty-targeted) deal. Releases the GIL."""
        opts_json = None if options is None else _as_json(options)
        return cast(
            FoundDeal | None,
            json.loads(self._inner.find_deal_json(options_json=opts_json, cancel=cancel)),
        )

    def safe_steps(self, state: StateData | Mapping[str, Any] | str) -> list[Step]:
        """Greedily collect provably safe forced moves without searching."""
        return cast(list[Step], json.loads(self._inner.safe_steps_json(_as_json(state))))

    def autocomplete(self, state: StateData | Mapping[str, Any] | str) -> AutoComplete:
        """Detect whether ``state`` can be auto-completed trivially and return the steps to play."""
        return cast(AutoComplete, json.loads(self._inner.autocomplete_json(_as_json(state))))

    def describe_step(
        self,
        state: StateData | Mapping[str, Any] | str,
        step: Step | Mapping[str, Any] | str,
    ) -> DescribeStepResult:
        """Play one step and return rich details (cards, onto, flipped, text) and the next state."""
        return cast(
            DescribeStepResult,
            json.loads(self._inner.describe_step_json(_as_json(state), _as_json(step))),
        )

    def describe_steps(
        self,
        state: StateData | Mapping[str, Any] | str,
        steps: Sequence[Step | Mapping[str, Any]] | str,
    ) -> list[StepDetails]:
        """Replay a sequence of steps and return rich details for each step."""
        steps_json = steps if isinstance(steps, str) else json.dumps(list(steps))
        return cast(
            list[StepDetails],
            json.loads(self._inner.describe_steps_json(_as_json(state), steps_json)),
        )

    def last_winnable(
        self,
        state: StateData | Mapping[str, Any] | str,
        history: Sequence[Step | Mapping[str, Any]] | str,
        *,
        max_states: int = 2_000_000,
        strategy: Literal["auto", "depth_first", "depth-first", "dfs", "best_first", "best-first", "bfs"] = "auto",
        timeout_ms: int | None = None,
        autoplay: bool = True,
        cancel: CancelToken | None = None,
    ) -> LastWinnable:
        """Find the most recent winnable position along ``history`` played from ``state``. Releases the GIL."""
        hist_json = history if isinstance(history, str) else json.dumps(list(history))
        return cast(
            LastWinnable,
            json.loads(
                self._inner.last_winnable_json(
                    _as_json(state),
                    hist_json,
                    max_states=max_states,
                    strategy=strategy,
                    timeout_ms=timeout_ms,
                    autoplay=autoplay,
                    cancel=cancel,
                )
            ),
        )

    def legal_steps(self, state: StateData | Mapping[str, Any] | str) -> list[Step]:
        """Return every legal single step in ``state``."""
        return cast(list[Step], json.loads(self._inner.legal_steps_json(_as_json(state))))

    def play_step(
        self,
        state: StateData | Mapping[str, Any] | str,
        step: Step | Mapping[str, Any] | str,
    ) -> StateData:
        """Play one step and return the resulting position (raises ValueError if illegal)."""
        return cast(StateData, json.loads(self._inner.play_step_json(_as_json(state), _as_json(step))))

    def is_won(self, state: StateData | Mapping[str, Any] | str) -> bool:
        """Return whether ``state`` is a won position."""
        return self._inner.is_won_json(_as_json(state))

    def score(self, state: StateData | Mapping[str, Any] | str) -> int | None:
        """Return points for ``state``, or ``None`` for non-scored games."""
        return self._inner.score_json(_as_json(state))

    def render(self, state: StateData | Mapping[str, Any] | str) -> str:
        """Render ``state`` as a human-readable ASCII board."""
        return self._inner.render_json(_as_json(state))
