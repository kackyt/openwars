import { act, render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useCameraStore } from "../../../../store/cameraStore";
import { useGameStore } from "../../../../store/gameStore";
import { startAdvisorSync, useAdvisorStore } from "../../store/advisorStore";
import { smallMap } from "../../testing/fixtures";
import { type FakeEngine, resetAdvisor, settle, showScene } from "../../testing/game";
import type { Strategy } from "../../types";

// 見る範囲の動かし方だけを確かめる。jsdom では Pixi を描けない
vi.mock("../../../../components/game/GameCanvas", () => ({ GameCanvas: () => null }));

import { AdvisorBoard } from ".";

describe("AdvisorBoard", () => {
  let engine: FakeEngine;
  let stop: () => void;
  const focusCells = vi.fn();
  const revealCells = vi.fn();
  const advisor = () => useAdvisorStore.getState();
  const calm = { ...smallMap.analysis, unit_threats: [], threat_cells: [], property_threats: [] };

  const none = { status: "none", note: "計画なし" } as const;
  const quiet: Strategy = {
    ...smallMap.strategy,
    attack: { status: "done" },
    captures: none,
    defenses: none,
    production: none,
  };

  beforeEach(async () => {
    resetAdvisor();
    focusCells.mockReset();
    revealCells.mockReset();
    useCameraStore.setState({ focusCells, revealCells });
    engine = showScene(smallMap);
    stop = startAdvisorSync();
    render(<AdvisorBoard reserved={{ right: 0, bottom: 0 }} />);
    act(() => advisor().setOpen(true));
    await act(settle);
    revealCells.mockReset();
  });
  afterEach(() => stop());

  it("欄を切り替えると、答えが来たときに 1 度だけ、見る範囲を合わせる", async () => {
    act(() => advisor().setTab("strategy"));
    await act(settle);
    expect(focusCells).toHaveBeenCalledTimes(1);
  });

  it("戦略の欄では、危ない部隊の答えも待ってから、見る範囲に含める", async () => {
    let answer: (value: unknown) => void = () => {};
    engine.advisorAnalyze.mockImplementation(
      () =>
        new Promise((resolve) => {
          answer = resolve;
        }),
    );
    act(() => useGameStore.setState({ unitData: [...smallMap.units] }));
    act(() => advisor().setTab("strategy"));
    await act(settle);
    expect(focusCells).not.toHaveBeenCalled();
    answer({ analysis: smallMap.analysis });
    await act(settle);
    expect(focusCells).toHaveBeenCalledTimes(1);
    const lost = smallMap.analysis.unit_threats.filter(({ predicted_loss }) => predicted_loss);
    expect(focusCells.mock.calls[0][0]).toEqual(expect.arrayContaining(lost.map(({ at }) => at)));
  });

  it("印のない答えが来たら予約を捨て、何手番も後に突然動かさない", async () => {
    engine.advisorStrategy.mockResolvedValue({ strategy: quiet });
    engine.advisorAnalyze.mockResolvedValue({ analysis: calm });
    act(() => useGameStore.setState({ unitData: [...smallMap.units] }));
    await act(settle);
    act(() => advisor().setTab("strategy"));
    await act(settle);
    expect(focusCells).not.toHaveBeenCalled();

    engine.advisorAnalyze.mockResolvedValue({ analysis: smallMap.analysis });
    act(() => useGameStore.setState({ unitData: [...smallMap.units] }));
    await act(settle);
    expect(focusCells).not.toHaveBeenCalled();
  });

  it("部隊を操作している間に返答が終わっても、盤面を動かさず、やめてから見せる", () => {
    const [unit] = smallMap.units;
    act(() => useGameStore.setState({ interactionState: "unit_selected" }));
    act(() => advisor().showRefs([{ kind: "unit", id: unit.id }]));
    expect(revealCells).not.toHaveBeenCalled();
    act(() => useGameStore.setState({ interactionState: "idle" }));
    expect(revealCells).toHaveBeenCalledWith([{ x: unit.x, y: unit.y }]);
  });
});
