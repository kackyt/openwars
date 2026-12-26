import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { useGameStore } from "../../../store/gameStore";
import { islandMap, smallMap } from "../testing/fixtures";
import { type FakeEngine, resetAdvisor, settle, showScene } from "../testing/game";
import { startAdvisorSync, useAdvisorStore } from "./advisorStore";

describe("advisorStore", () => {
  let engine: FakeEngine;
  let stop: () => void;
  const advisor = () => useAdvisorStore.getState();
  /** 盤面が変わったことにする。中身が同じでも、同期のたびに配列は入れ替わる */
  const changeBoard = () => useGameStore.setState({ unitData: [...smallMap.units] });

  beforeEach(async () => {
    resetAdvisor();
    engine = showScene(smallMap);
    stop = startAdvisorSync();
    await settle();
  });
  afterEach(() => stop());

  const calls = () =>
    engine.advisorCandidates.mock.calls.length +
    engine.advisorAnalyze.mock.calls.length +
    engine.advisorStrategy.mock.calls.length;

  it("最初は閉じていて、盤面が変わってもエンジンに問い合わせない", async () => {
    expect(advisor().open).toBe(false);
    changeBoard();
    await settle();
    expect(calls()).toBe(0);
  });

  it("開くと、見ている欄に要る答えだけを求める", async () => {
    advisor().setOpen(true);
    await settle();
    expect(advisor().candidates.value).toEqual(smallMap.candidates);
    expect(advisor().analysis.value).toEqual(smallMap.analysis);
    expect(engine.advisorStrategy).not.toHaveBeenCalled();

    advisor().setTab("strategy");
    await settle();
    expect(advisor().strategy.value).toEqual(smallMap.strategy);
    // 同じ盤面の答えは使い回す
    expect(engine.advisorAnalyze).toHaveBeenCalledTimes(1);
  });

  it.each([
    ["敵 AI の手番中", { turnInfo: { turn: 5, phase: "P2", funds: 0 } }],
    ["敵 AI が考えている間", { interactionState: "ai_thinking" as const }],
    ["部隊を操作している途中", { interactionState: "unit_selected" as const }],
    ["決着した後", { gameOver: { winner: 1 } }],
  ])("%sは問い合わせない", async (_, state) => {
    useGameStore.setState(state);
    advisor().setOpen(true);
    changeBoard();
    await settle();
    expect(calls()).toBe(0);
  });

  it("操作が終わると、問い合わせを再開する", async () => {
    useGameStore.setState({ interactionState: "unit_selected" });
    advisor().setOpen(true);
    await settle();
    useGameStore.setState({ interactionState: "idle" });
    await settle();
    expect(advisor().candidates.status).toBe("ready");
  });

  it("盤面が変わると、前の盤面の答えをすぐに消し、求め直す", async () => {
    advisor().setOpen(true);
    await settle();
    const before = advisor().revision;
    changeBoard();
    expect(advisor().revision).toBe(before + 1);
    expect(advisor().candidates.value).toBeNull();
    await settle();
    expect(advisor().candidates.value).toEqual(smallMap.candidates);
    expect(engine.advisorCandidates).toHaveBeenCalledTimes(2);
  });

  it("待っている間に盤面が変わった答えは捨てる", async () => {
    let answerOld: (answer: unknown) => void = () => {};
    engine.advisorCandidates.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          answerOld = resolve;
        }),
    );
    advisor().setOpen(true);
    await settle();
    changeBoard();
    await settle();
    answerOld({ candidates: islandMap.candidates });
    await settle();
    expect(advisor().candidates.value).toEqual(smallMap.candidates);
  });

  it("エンジンが断ったら、理由の文を残し、もう一度求められる", async () => {
    engine.advisorCandidates.mockResolvedValueOnce({
      error: { code: "no_proposal", message: "提案できる手が見つかりません" },
    });
    advisor().setOpen(true);
    await settle();
    expect(advisor().candidates).toMatchObject({
      status: "error",
      value: null,
      message: "提案できる手が見つかりません",
    });

    await advisor().refresh();
    expect(advisor().candidates.status).toBe("ready");
  });

  it("閉じて開き直すと、欄と選んでいた対象が戻る", async () => {
    const target = { kind: "unit", id: smallMap.units[0].id } as const;
    advisor().setOpen(true);
    advisor().setTab("threat");
    advisor().pin(target);
    advisor().setOpen(false);
    advisor().setOpen(true);
    await settle();
    expect(advisor().tab).toBe("threat");
    expect(advisor().pinned).toEqual(target);
  });

  it("開閉をブラウザに覚えさせる", () => {
    advisor().setOpen(true);
    expect(localStorage.getItem("openwars_advisor_open")).toBe("true");
    advisor().setOpen(false);
    expect(localStorage.getItem("openwars_advisor_open")).toBe("false");
  });

  it("盤面が変わっても、同じ手が残っていれば選んだままにし、なくなれば外す", async () => {
    advisor().setOpen(true);
    await settle();
    advisor().pin({ kind: "move", move: smallMap.candidates[1].move });

    changeBoard();
    await settle();
    expect(advisor().pinned).toEqual({ kind: "move", move: smallMap.candidates[1].move });

    engine.advisorCandidates.mockResolvedValue({ candidates: islandMap.candidates });
    engine.advisorAnalyze.mockResolvedValue({ analysis: islandMap.analysis });
    changeBoard();
    await settle();
    expect(advisor().pinned).toBeNull();
  });

  it("選んでいた部隊がいなくなれば外す", () => {
    const [gone, ...rest] = smallMap.units;
    advisor().pin({ kind: "unit", id: gone.id });
    useGameStore.setState({ unitData: rest });
    expect(advisor().pinned).toBeNull();
  });

  it("欄を切り替えると、選んでいた対象を外す", () => {
    advisor().pin({ kind: "unit", id: smallMap.units[0].id });
    advisor().setTab("strategy");
    expect(advisor().pinned).toBeNull();
  });
});
