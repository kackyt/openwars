/**
 * @file executionStore.ts
 * @description 参謀本部からの手の実行。1 手ずつの実行と、「この手番は任せる」を受け持ちます。
 * 盤面が動くのは、プレイヤーがどちらかのボタンを押したときだけです。会話からは呼びません。
 */
import type { Remote } from "comlink";
import { create } from "zustand";
import { persist } from "zustand/middleware";
import { MAX_AI_ACTION_LOOPS, useGameStore } from "../../../store/gameStore";
import type { UnitData } from "../../../types/game";
import type { EngineWorker } from "../../../worker/engineWorker";
import { executeMove, queryCandidates } from "../api";
import { unitLabel } from "../labels";
import type { ProposedMove } from "../types";
import { canAsk, useAdvisorStore } from "./advisorStore";

/** 間を置いて任せるときの、1 手の間隔の下限 (ms)。これより速いと、手を目で追えず、途中で止められない */
export const MIN_STEP_MS = 300;

/** 任せて打った手 */
export interface DelegatedMove {
  label: string;
  /** エンジンの短い理由 */
  reason: string;
  /** 動いた部隊か、作った部隊の兵種 */
  unitType: string | null;
  /** この手で倒された部隊の名前 */
  destroyed: { enemies: string[]; own: string[] };
}

/** 任せた手番の終わり方。limit は、手数の上限に達したとき */
export type DelegationOutcome = "done" | "stopped" | "limit" | "failed";

interface ExecutionState {
  /** 実行している途中か。single は 1 手だけ、delegation は任せた手番 */
  running: "single" | "delegation" | null;
  /** 止めるボタンを押してから、止まるまでの間か */
  stopping: boolean;
  /** この手番に任せて打った手。途中で止めて任せ直しても続ける */
  log: DelegatedMove[];
  outcome: DelegationOutcome | null;
  /** 実行できなかった理由。盤面が変わると消す */
  message: string | null;
  /** 任せたときに、1 手ごとに間を置くか。このブラウザに保存する */
  isPaced: boolean;

  /** `revision` の盤面で見た手を 1 つ実行する */
  execute: (move: ProposedMove, revision: number) => Promise<void>;
  /** おすすめの手を、手番終了の直前まで 1 手ずつ実行する */
  delegate: () => Promise<void>;
  /** 任せるのをやめる。打っている途中の手は終わらせる */
  stop: () => void;
  /** 間を置くかを切り替える。任せている途中なら、次の手から効く */
  setPaced: (isPaced: boolean) => void;
}

type Result = Partial<Pick<ExecutionState, "outcome" | "message">>;

const cleared = { log: [], outcome: null, message: null };

const pause = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

/** 手を打ち、画面を新しい盤面に合わせます。撃破された部隊の ID を返します。 */
const perform = async (
  worker: Remote<EngineWorker>,
  move: ProposedMove,
  version: number,
): Promise<string[]> => {
  const destroyed = await executeMove(worker, move, version);
  await useGameStore
    .getState()
    .syncGameState(destroyed.length > 0 ? { recentlyDestroyedUnitIds: destroyed } : undefined);
  return destroyed;
};

/** 打つ前の盤面から、手をする部隊の兵種と、倒された部隊の名前を求めます。 */
const describe = (move: ProposedMove, destroyed: string[], unitsBefore: UnitData[]) => {
  const actor = "unit" in move ? unitsBefore.find(({ id }) => id === move.unit) : undefined;
  const lost = unitsBefore.filter(({ id }) => destroyed.includes(id));
  return {
    unitType: move.kind === "produce" ? move.unit_type : (actor?.type ?? null),
    destroyed: {
      enemies: lost.filter(({ faction }) => faction !== actor?.faction).map(unitLabel),
      own: lost.filter(({ faction }) => faction === actor?.faction).map(unitLabel),
    },
  };
};

export const useExecutionStore = create<ExecutionState>()(
  persist(
    (set, get) => {
      /** 盤面の操作を止めて `task` を行い、終わったら戻します。`isCurrent` は、同じ対局が続いているか */
      const run = async (
        mode: NonNullable<ExecutionState["running"]>,
        task: (worker: Remote<EngineWorker>, isCurrent: () => boolean) => Promise<Result>,
      ) => {
        const game = useGameStore.getState();
        if (!game.engineWorker || !canAsk(game)) return;
        const isCurrent = () => useGameStore.getState().gameEpoch === game.gameEpoch;

        useGameStore.setState({
          interactionState: mode === "single" ? "advisor_acting" : "advisor_delegating",
        });
        set({ running: mode, stopping: false, outcome: null, message: null });
        let result: Result;
        try {
          result = await task(game.engineWorker, isCurrent);
        } catch (error) {
          // 画面が古くて断られたのかもしれないので、盤面に合わせ直してから理由を出す
          if (isCurrent()) await useGameStore.getState().syncGameState();
          const message = error instanceof Error ? error.message : String(error);
          result = { message, outcome: mode === "delegation" ? "failed" : null };
        }
        set({ running: null, stopping: false, ...(isCurrent() ? result : cleared) });
        if (isCurrent()) useGameStore.setState({ interactionState: "idle" });
      };

      return {
        running: null,
        stopping: false,
        ...cleared,
        isPaced: true,

        execute: async (move, revision) => {
          const { revision: current, boardVersion } = useAdvisorStore.getState();
          // 前の盤面で見た手は打たない。手番を終えるのは End Turn だけ
          if (revision !== current || boardVersion === null || move.kind === "end_turn") return;
          await run("single", async (worker) => {
            await perform(worker, move, boardVersion);
            return {};
          });
        },

        delegate: () =>
          run("delegation", async (worker, isCurrent) => {
            for (let count = 0; count < MAX_AI_ACTION_LOOPS; count++) {
              const startedAt = performance.now();
              const { value, version } = await queryCandidates(worker, 1);
              if (!isCurrent()) return {};
              if (get().stopping) return { outcome: "stopped" };
              const [first] = value;
              if (!first || first.move.kind === "end_turn") return { outcome: "done" };

              const unitsBefore = useGameStore.getState().unitData;
              const destroyed = await perform(worker, first.move, version);
              if (!isCurrent()) return {};
              const entry: DelegatedMove = {
                label: first.label,
                reason: first.reason?.summary ?? "",
                ...describe(first.move, destroyed, unitsBefore),
              };
              set(({ log }) => ({ log: [...log, entry] }));
              if (useGameStore.getState().gameOver) return { outcome: "done" };

              // 間を置かないときも一度は譲り、画面の描き直しと「止める」を受け付ける
              const step = get().isPaced ? MIN_STEP_MS : 0;
              await pause(Math.max(0, step - (performance.now() - startedAt)));
              if (!isCurrent()) return {};
              if (get().stopping) return { outcome: "stopped" };
            }
            return { outcome: "limit" };
          }),

        stop: () => {
          if (get().running === "delegation") set({ stopping: true });
        },

        setPaced: (isPaced) => set({ isPaced }),
      };
    },
    { name: "openwars_advisor_execution", partialize: ({ isPaced }) => ({ isPaced }) },
  ),
);

/** 盤面と手番を見張り、古くなった記録を消します。戻り値は、見張りをやめる関数です。 */
export const startExecutionSync = (): (() => void) => {
  const stopBoard = useAdvisorStore.subscribe(({ revision }, previous) => {
    if (revision !== previous.revision && useExecutionStore.getState().message) {
      useExecutionStore.setState({ message: null });
    }
  });
  const stopGame = useGameStore.subscribe(({ gameEpoch, turnInfo }, previous) => {
    const sameTurn =
      gameEpoch === previous.gameEpoch &&
      turnInfo?.turn === previous.turnInfo?.turn &&
      turnInfo?.phase === previous.turnInfo?.phase;
    if (!sameTurn) useExecutionStore.setState(cleared);
  });
  return () => {
    stopBoard();
    stopGame();
  };
};
