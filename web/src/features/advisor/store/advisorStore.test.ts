import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { useGameStore } from "../../../store/gameStore";
import { moveKey } from "../moves";
import { islandMap, smallMap } from "../testing/fixtures";
import { type FakeEngine, resetAdvisor, settle, showScene } from "../testing/game";
import { keptAnswers, startAdvisorSync, useAdvisorStore } from "./advisorStore";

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
    ["End Turn を押してから手番が移るまで", { endingTurn: true }],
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

  describe("前の答えを出し続ける", () => {
    const kept = () => keptAnswers(advisor());
    const open = async () => {
      advisor().setTab("strategy");
      advisor().setOpen(true);
      await settle();
    };

    it("手を打つと、新しい答えがそろうまで、求めたときの盤面と一緒に残す", async () => {
      await open();
      expect(kept()).toBeNull();
      const [, ...rest] = smallMap.units;
      useGameStore.setState({ unitData: rest });
      expect(kept()?.strategy.value).toEqual(smallMap.strategy);
      expect(kept()?.board.units).toEqual(smallMap.units);

      let answer: (value: unknown) => void = () => {};
      engine.advisorStrategy.mockImplementation(
        () =>
          new Promise((resolve) => {
            answer = resolve;
          }),
      );
      await settle();
      // 片方だけ届いても、混ぜて出さない
      expect(advisor().analysis.status).toBe("ready");
      expect(kept()).not.toBeNull();
      answer({ strategy: smallMap.strategy });
      await settle();
      expect(kept()).toBeNull();
    });

    it("参謀本部から 1 手だけ打ったときも残す", async () => {
      await open();
      useGameStore.setState({ interactionState: "advisor_acting" });
      changeBoard();
      expect(kept()?.strategy.value).toEqual(smallMap.strategy);
      useGameStore.setState({ interactionState: "idle" });
      await settle();
      expect(kept()).toBeNull();
    });

    it("答えが届く前に続けて手を打っても、残したままにする", async () => {
      await open();
      changeBoard();
      changeBoard();
      expect(kept()?.strategy.value).toEqual(smallMap.strategy);
    });

    it("新しい答えを断られたら、残さずに理由を出せるようにする", async () => {
      await open();
      engine.advisorStrategy.mockResolvedValue({ error: { code: "no_proposal", message: "x" } });
      changeBoard();
      await settle();
      expect(advisor().strategy.status).toBe("error");
      expect(kept()).toBeNull();
    });

    it.each([
      ["手番が移る", { turnInfo: { turn: 5, phase: "P2", funds: 0 } }],
      ["次のターンになる", { turnInfo: { ...smallMap.turnInfo, turn: 99 } }],
      ["手番を任せている間に盤面が変わる", { interactionState: "advisor_delegating" as const }],
      ["操作の途中で盤面が変わる", { interactionState: "drop_unit_selection" as const }],
      ["決着する", { gameOver: { winner: 1 } }],
      ["別の対局になる", { gameEpoch: 99 }],
    ])("%sと、残さない", async (_, state) => {
      await open();
      useGameStore.setState({ ...state, unitData: [...smallMap.units] });
      expect(kept()).toBeNull();
    });

    it("対局の番号が先に変わり、盤面が後から届いても、前の対局の答えを残さない", async () => {
      await open();
      useGameStore.setState({ gameEpoch: 99 });
      changeBoard();
      expect(kept()).toBeNull();
    });

    it("閉じている間に盤面が変わったら、開き直しても残さない", async () => {
      await open();
      advisor().setOpen(false);
      changeBoard();
      advisor().setOpen(true);
      expect(kept()).toBeNull();
    });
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
    advisor().setTab("strategy");
    advisor().pin(target);
    advisor().setOpen(false);
    advisor().setOpen(true);
    await settle();
    expect(advisor().tab).toBe("strategy");
    expect(advisor().pinned).toEqual(target);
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

  it("ロードすると、同じ ID の部隊がいても、選んでいた対象を外す", () => {
    advisor().pin({ kind: "unit", id: smallMap.units[0].id });
    useGameStore.setState((state) => ({ gameEpoch: state.gameEpoch + 1 }));
    expect(advisor().pinned).toBeNull();
  });

  it("札に触れたまま閉じても、開き直したときに強調が残らない", () => {
    advisor().setOpen(true);
    advisor().touchRef({ kind: "unit", id: smallMap.units[0].id });
    advisor().setOpen(false);
    advisor().setOpen(true);
    expect(advisor().touchedRef).toBeNull();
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

  describe("比較", () => {
    const [first, second, third] = smallMap.candidates.map(({ move }) => move);

    beforeEach(async () => {
      advisor().setOpen(true);
      await settle();
    });

    it("2 手を選ぶと比べ、1 手に戻すと消える", async () => {
      advisor().toggleCompare(first);
      await settle();
      expect(engine.advisorCompare).not.toHaveBeenCalled();

      advisor().toggleCompare(second);
      await settle();
      expect(engine.advisorCompare).toHaveBeenCalledWith([first, second]);
      expect(advisor().comparison.value).toEqual(smallMap.comparison.slice(0, 2));

      advisor().toggleCompare(first);
      expect(advisor().compareList).toEqual([second]);
      expect(advisor().comparison.status).toBe("idle");
    });

    it("先に始めた比較の答えが後から届いても、今の選び方の結果を保つ", async () => {
      let answerOld: (answer: unknown) => void = () => {};
      engine.advisorCompare.mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            answerOld = resolve;
          }),
      );
      advisor().toggleCompare(first);
      advisor().toggleCompare(second);
      advisor().toggleCompare(third);
      await settle();
      answerOld({ moves: [] });
      await settle();
      expect(advisor().comparison.value).toEqual(smallMap.comparison);
    });

    it("5 手目は加えない", () => {
      for (const { move } of smallMap.candidates) advisor().toggleCompare(move);
      expect(advisor().compareList).toHaveLength(4);
    });

    it("盤面が変わると空にする", () => {
      advisor().toggleCompare(first);
      advisor().toggleCompare(second);
      changeBoard();
      expect(advisor().compareList).toEqual([]);
      expect(advisor().comparison.status).toBe("idle");
    });
  });

  describe("手の事実", () => {
    it("候補の事実は、聞き直さずに使える", async () => {
      advisor().setOpen(true);
      await settle();
      const [, second] = smallMap.candidates;
      advisor().pin({ kind: "move", move: second.move });
      await settle();
      expect(advisor().moveFacts[moveKey(second.move)]).toEqual(second.facts);
      expect(engine.advisorCompare).not.toHaveBeenCalled();
    });

    it("候補にない手を選ぶと、事実を求める", async () => {
      advisor().setOpen(true);
      await settle();
      const move = { kind: "wait", unit: smallMap.units[0].id, to: { x: 0, y: 0 } } as const;
      const [answer] = smallMap.comparison;
      engine.advisorCompare.mockResolvedValueOnce({ moves: [answer] });
      advisor().pin({ kind: "move", move });
      await settle();
      expect(engine.advisorCompare).toHaveBeenCalledWith([move]);
      expect(advisor().moveFacts[moveKey(move)]).toEqual(answer.facts);
    });
  });

  describe("返答の強調", () => {
    const ref = { kind: "unit", id: smallMap.units[0].id } as const;

    it("返答が何にも触れていなければ、見る範囲を動かす予約をしない", () => {
      advisor().clearCameraRequest();
      advisor().showRefs([]);
      expect(advisor().cameraRequest).toBeNull();
      advisor().showRefs([ref]);
      expect(advisor().cameraRequest).toBe("reply");
    });

    it.each([
      ["盤面が変わる", () => changeBoard()],
      ["欄を切り替える", () => advisor().setTab("strategy")],
      ["別の対象を選ぶ", () => advisor().pin({ kind: "unit", id: smallMap.units[1].id })],
    ])("%sと消える", (_, change) => {
      advisor().showRefs([ref]);
      advisor().touchRef(ref);
      change();
      expect(advisor().replyRefs).toEqual([]);
      expect(advisor().touchedRef).toBeNull();
    });
  });
});
