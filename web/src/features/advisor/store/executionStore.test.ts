import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MAX_AI_ACTION_LOOPS, useGameStore } from "../../../store/gameStore";
import { unitLabel } from "../labels";
import { smallMap } from "../testing/fixtures";
import { type FakeEngine, FIRST_VERSION, resetAdvisor, showScene } from "../testing/game";
import type { Candidate } from "../types";
import { startAdvisorSync, useAdvisorStore } from "./advisorStore";
import { MIN_STEP_MS, startExecutionSync, useExecutionStore } from "./executionStore";

const [first, second] = smallMap.candidates;
const endTurn: Candidate = { ...first, move: { kind: "end_turn" }, label: "ターン終了" };

describe("executionStore", () => {
  let engine: FakeEngine;
  let stops: (() => void)[];
  const advisor = () => useAdvisorStore.getState();
  const execution = () => useExecutionStore.getState();
  const game = () => useGameStore.getState();
  const executed = () => engine.advisorExecute.mock.calls.map(([request]) => request);
  /** 時計を進めて、その間の処理を終わらせる */
  const wait = (ms = 0) => vi.advanceTimersByTimeAsync(ms);

  /** 任せたときに、`moves` の順に勧めるエンジンにする。その後は手番の終了を勧める */
  const recommend = (...moves: Candidate[]) =>
    engine.advisorCandidates.mockImplementation(async () => {
      const done = engine.advisorExecute.mock.calls.length;
      return { board_version: FIRST_VERSION + done, candidates: [moves[done] ?? endTurn] };
    });

  beforeEach(async () => {
    vi.useFakeTimers();
    resetAdvisor();
    engine = showScene(smallMap);
    stops = [startAdvisorSync(), startExecutionSync()];
    advisor().setOpen(true);
    await wait();
  });
  afterEach(() => {
    for (const stop of stops) stop();
    vi.useRealTimers();
  });

  describe("1 手の実行", () => {
    it("見たときの盤面の版を添えて実行し、画面を合わせ直して、次の手を求める", async () => {
      const { revision } = advisor();
      await execution().execute(second.move, revision);
      expect(executed()).toEqual([{ move: second.move, board_version: FIRST_VERSION }]);
      expect(engine.getUnits).toHaveBeenCalledTimes(1);
      expect(advisor().revision).toBe(revision + 1);
      expect(game().interactionState).toBe("idle");

      await wait();
      expect(advisor().candidates.status).toBe("ready");
      expect(advisor().boardVersion).toBe(FIRST_VERSION + 1);
    });

    it("撃破された部隊を、演出のために伝える", async () => {
      engine.advisorExecute.mockResolvedValueOnce({ destroyed: ["12"] });
      await execution().execute(first.move, advisor().revision);
      expect(game().recentlyDestroyedUnitIds).toEqual(["12"]);
    });

    it("前の盤面で見た手は、エンジンに送らない", async () => {
      const old = advisor().revision;
      useGameStore.setState({ unitData: [...smallMap.units] });
      await wait();
      await execution().execute(first.move, old);
      expect(executed()).toEqual([]);
    });

    it("エンジンの盤面だけが進んでいて断られたら、画面を合わせ直して理由を出す", async () => {
      engine.advisorExecute.mockResolvedValueOnce({
        error: { code: "stale_board", message: "盤面が変わりました。もう一度聞いてください" },
      });
      await execution().execute(first.move, advisor().revision);
      expect(engine.getUnits).toHaveBeenCalledTimes(1);
      expect(execution()).toMatchObject({
        running: null,
        message: "盤面が変わりました。もう一度聞いてください",
      });
      expect(game().interactionState).toBe("idle");

      // 次に盤面が変わったら、前の理由は消す
      useGameStore.setState({ unitData: [...smallMap.units] });
      expect(execution().message).toBeNull();
    });

    it.each([
      ["部隊を操作している途中", { interactionState: "unit_selected" as const }],
      ["敵 AI が考えている間", { interactionState: "ai_thinking" as const }],
      ["敵の手番", { turnInfo: { turn: 5, phase: "P2", funds: 0 } }],
      ["End Turn を押した後", { endingTurn: true }],
      ["決着した後", { gameOver: { winner: 1 } }],
    ])("%sは、1 手も任せるのも始めない", async (_, state) => {
      useGameStore.setState(state);
      await execution().execute(first.move, advisor().revision);
      await execution().delegate();
      expect(executed()).toEqual([]);
      expect(execution().running).toBeNull();
    });

    it("手番を終える手は実行しない", async () => {
      await execution().execute({ kind: "end_turn" }, advisor().revision);
      expect(executed()).toEqual([]);
    });

    it("続けて押しても、2 回は打たない", async () => {
      const { revision } = advisor();
      await Promise.all([
        execution().execute(first.move, revision),
        execution().execute(first.move, revision),
      ]);
      expect(executed()).toHaveLength(1);
    });
  });

  describe("この手番は任せる", () => {
    it("手番終了の直前まで打ち、各手の理由を残す。手番は終えない", async () => {
      recommend(first, second);
      const finished = execution().delegate();
      expect(game().interactionState).toBe("advisor_delegating");
      await wait(MIN_STEP_MS * 3);
      await finished;

      expect(executed()).toEqual([
        { move: first.move, board_version: FIRST_VERSION },
        { move: second.move, board_version: FIRST_VERSION + 1 },
      ]);
      expect(execution()).toMatchObject({ running: null, outcome: "done", message: null });
      expect(execution().log.map(({ label, reason }) => [label, reason])).toEqual([
        [first.label, first.reason?.summary],
        [second.label, second.reason?.summary ?? ""],
      ]);
      expect(game().interactionState).toBe("idle");
    });

    it("1 手ごとに盤面を更新し、手を追える間隔を空ける", async () => {
      recommend(first, second);
      void execution().delegate();
      await wait(MIN_STEP_MS - 1);
      expect(executed()).toHaveLength(1);
      expect(engine.getUnits).toHaveBeenCalledTimes(1);
      expect(execution().log).toHaveLength(1);
      await wait(1);
      expect(executed()).toHaveLength(2);
      await wait(MIN_STEP_MS);
    });

    it("間を置かない設定なら、待たずに打ち終える", async () => {
      recommend(first, second);
      execution().setPaced(false);
      void execution().delegate();
      await wait(10);
      expect(executed()).toHaveLength(2);
      expect(execution()).toMatchObject({ running: null, outcome: "done" });
    });

    it("間を置かなくても、途中で止められる", async () => {
      recommend(first, second);
      execution().setPaced(false);
      const stopWatching = useExecutionStore.subscribe(({ log }) => {
        if (log.length === 1) setTimeout(() => execution().stop(), 0);
      });
      void execution().delegate();
      await wait(10);
      stopWatching();
      expect(executed()).toHaveLength(1);
      expect(execution().outcome).toBe("stopped");
    });

    it("間を置くかの設定だけを保存する", () => {
      execution().setPaced(false);
      const saved = JSON.parse(localStorage.getItem("openwars_advisor_execution") ?? "{}");
      expect(saved.state).toEqual({ isPaced: false });
    });

    it("倒された部隊を、敵と自軍に分けて記録する", async () => {
      const own = smallMap.units.find(({ faction }) => faction === "green");
      const enemy = smallMap.units.find(({ faction }) => faction === "blue");
      if (!own || !enemy) throw new Error();
      recommend(first);
      engine.advisorExecute.mockResolvedValueOnce({ destroyed: [own.id, enemy.id] });
      void execution().delegate();
      await wait(MIN_STEP_MS);
      expect(execution().log[0].destroyed).toEqual({
        enemies: [unitLabel(enemy)],
        own: [unitLabel(own)],
      });
    });

    it("止めると、次の手を打たずに止まる。任せ直すと、記録を続ける", async () => {
      recommend(first, second);
      void execution().delegate();
      await wait(1);
      execution().stop();
      expect(execution().stopping).toBe(true);
      await wait(MIN_STEP_MS);
      expect(executed()).toHaveLength(1);
      expect(execution()).toMatchObject({ running: null, stopping: false, outcome: "stopped" });
      expect(game().interactionState).toBe("idle");

      void execution().delegate();
      await wait(MIN_STEP_MS * 2);
      expect(execution().outcome).toBe("done");
      expect(execution().log).toHaveLength(2);
    });

    it("次の手を考えている間に止めたら、その手は打たない", async () => {
      let answer: (value: unknown) => void = () => {};
      engine.advisorCandidates.mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            answer = resolve;
          }),
      );
      void execution().delegate();
      execution().stop();
      answer({ board_version: FIRST_VERSION, candidates: [first] });
      await wait();
      expect(executed()).toEqual([]);
      expect(execution().outcome).toBe("stopped");
    });

    it("サイドバーを閉じても続く", async () => {
      recommend(first, second);
      void execution().delegate();
      await wait(1);
      advisor().setOpen(false);
      await wait(MIN_STEP_MS * 2);
      expect(executed()).toHaveLength(2);
      expect(execution().outcome).toBe("done");
    });

    it("手数の上限で止まる", async () => {
      void execution().delegate();
      await wait(MIN_STEP_MS * (MAX_AI_ACTION_LOOPS + 1));
      expect(executed()).toHaveLength(MAX_AI_ACTION_LOOPS);
      expect(execution().outcome).toBe("limit");
    });

    it("決着したら止まる", async () => {
      engine.checkGameOver.mockResolvedValue({ winner: 1 });
      void execution().delegate();
      await wait(MIN_STEP_MS * 3);
      expect(executed()).toHaveLength(1);
      expect(execution().outcome).toBe("done");
    });

    it("途中で失敗したら、理由を出して盤面の操作に戻す", async () => {
      engine.advisorCandidates.mockRejectedValueOnce(new Error("unreachable"));
      await execution().delegate();
      expect(execution()).toMatchObject({ outcome: "failed", message: "unreachable" });
      expect(game().interactionState).toBe("idle");
    });

    it("途中で別の対局になったら、続きを打たず、新しい対局の状態に触れない", async () => {
      recommend(first, second);
      void execution().delegate();
      await wait(1);
      useGameStore.setState({ gameEpoch: game().gameEpoch + 1, interactionState: "ai_thinking" });
      await wait(MIN_STEP_MS * 2);
      expect(executed()).toHaveLength(1);
      expect(execution()).toMatchObject({ running: null, log: [], outcome: null });
      expect(game().interactionState).toBe("ai_thinking");
    });

    it("手番が変わったら、記録を消す", async () => {
      recommend(first);
      void execution().delegate();
      await wait(MIN_STEP_MS * 2);
      expect(execution().log).toHaveLength(1);
      useGameStore.setState({ turnInfo: { turn: 5, phase: "P2", funds: 0 } });
      expect(execution()).toMatchObject({ log: [], outcome: null });
    });
  });
});
