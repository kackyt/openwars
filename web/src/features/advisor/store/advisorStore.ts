/**
 * @file advisorStore.ts
 * @description 助言サイドバーの状態。開閉、見ている欄、選んだ対象と、エンジンの答えを持ちます。
 */
import type { Remote } from "comlink";
import { create } from "zustand";
import { type GameState, useGameStore } from "../../../store/gameStore";
import { isAiPhase } from "../../../types/player";
import type { EngineWorker } from "../../../worker/engineWorker";
import { queryAnalysis, queryCandidates, queryStrategy } from "../api";
import { sameCell, sameMove } from "../moves";
import type { BoardAnalysis, Candidate, Cell, ProposedMove, Strategy } from "../types";

const OPEN_KEY = "openwars_advisor_open";

export type AdvisorTab = "recommend" | "strategy" | "threat";

/** 一覧で触れているか選んだもの */
export type AdvisorTarget =
  | { kind: "move"; move: ProposedMove }
  | { kind: "capture" | "defense"; at: Cell }
  | { kind: "unit"; id: string };

/** エンジンに求めた答え */
export interface Loadable<T> {
  status: "idle" | "loading" | "ready" | "error";
  value: T | null;
  message: string | null;
}

interface Answers {
  candidates: Loadable<Candidate[]>;
  analysis: Loadable<BoardAnalysis>;
  strategy: Loadable<Strategy>;
}

interface AdvisorState extends Answers {
  open: boolean;
  tab: AdvisorTab;
  /** 押して選んだ対象。会話の対象にもなる */
  pinned: AdvisorTarget | null;
  /** 触れている対象。離すと pinned の表示に戻る */
  hovered: AdvisorTarget | null;
  /** 盤面が変わるたびに 1 進む番号。違う番号のときの答えは使わない */
  revision: number;

  setOpen: (open: boolean) => void;
  setTab: (tab: AdvisorTab) => void;
  pin: (target: AdvisorTarget | null) => void;
  hover: (target: AdvisorTarget | null) => void;
  /** 見ている欄に要る答えのうち、今の盤面のものがないものを求める */
  refresh: () => Promise<void>;
}

const idle = <T>(): Loadable<T> => ({ status: "idle", value: null, message: null });
const noAnswers = (): Answers => ({ candidates: idle(), analysis: idle(), strategy: idle() });

const QUERIES: {
  [K in keyof Answers]: (worker: Remote<EngineWorker>) => Promise<NonNullable<Answers[K]["value"]>>;
} = {
  candidates: (worker) => queryCandidates(worker),
  analysis: queryAnalysis,
  strategy: queryStrategy,
};

/** 欄ごとに要る答え */
const NEEDS: Record<AdvisorTab, (keyof Answers)[]> = {
  recommend: ["candidates", "analysis"],
  strategy: ["strategy", "analysis"],
  threat: ["analysis"],
};

/** 人間の手番で、決着していないか。操作の途中でもよい */
export const canQueryEngine = (game: GameState): boolean =>
  game.isEngineReady &&
  !game.gameOver &&
  !!game.turnInfo &&
  !isAiPhase(game.turnInfo.phase, game.playerSettings) &&
  game.interactionState !== "ai_thinking";

/** 助言を求められるか。部隊を操作している途中は求めない */
export const canAsk = (game: GameState): boolean =>
  canQueryEngine(game) && game.interactionState === "idle";

const loadOpen = (): boolean => {
  try {
    return localStorage.getItem(OPEN_KEY) === "true";
  } catch {
    return false;
  }
};

const saveOpen = (open: boolean) => {
  try {
    localStorage.setItem(OPEN_KEY, String(open));
  } catch {
    // 保存できない設定のブラウザでは、次に開いたときに閉じた状態から始まるだけでよい
  }
};

/** 選んでいた対象が、今の盤面と答えにまだあるか。答えがまだなければ、あるものとする */
const stillThere = (target: AdvisorTarget, state: Answers): boolean => {
  switch (target.kind) {
    case "unit":
      return useGameStore.getState().unitData.some((unit) => unit.id === target.id);
    case "move": {
      const { value: candidates } = state.candidates;
      const { value: analysis } = state.analysis;
      if (!candidates || !analysis) return true;
      return [...candidates, ...analysis.kills, ...analysis.captures].some(({ move }) =>
        sameMove(move, target.move),
      );
    }
    case "capture":
    case "defense": {
      const { value: strategy } = state.strategy;
      if (!strategy) return true;
      const [planned, others] =
        target.kind === "capture"
          ? [strategy.captures, strategy.other_captures]
          : [strategy.defenses, strategy.other_threats];
      const all = [...(planned.status === "planned" ? planned.value : []), ...others];
      return all.some(({ at }) => sameCell(at, target.at));
    }
  }
};

export const useAdvisorStore = create<AdvisorState>((set, get) => {
  const load = async <K extends keyof Answers>(key: K, worker: Remote<EngineWorker>) => {
    const { revision } = get();
    // TypeScript は、計算したキーと値の対応を Partial<AdvisorState> として確かめられない
    const put = (answer: Loadable<unknown>) => set({ [key]: answer } as Partial<AdvisorState>);
    put({ status: "loading", value: null, message: null });
    let answer: Loadable<unknown>;
    try {
      answer = { status: "ready", value: await QUERIES[key](worker), message: null };
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      answer = { status: "error", value: null, message };
    }
    // 待っている間に盤面が変わっていたら、前の盤面の答えなので捨てる
    if (get().revision !== revision) return;
    put(answer);
    const { pinned } = get();
    if (pinned && !stillThere(pinned, get())) set({ pinned: null });
  };

  return {
    ...noAnswers(),
    open: loadOpen(),
    tab: "recommend",
    pinned: null,
    hovered: null,
    revision: 0,

    setOpen: (open) => {
      saveOpen(open);
      set({ open, hovered: null });
      void get().refresh();
    },

    setTab: (tab) => {
      set({ tab, pinned: null, hovered: null });
      void get().refresh();
    },

    pin: (pinned) => set({ pinned }),
    hover: (hovered) => set({ hovered }),

    refresh: async () => {
      const game = useGameStore.getState();
      const { engineWorker } = game;
      const { open, tab } = get();
      if (!open || !engineWorker || !canAsk(game)) return;
      const missing = NEEDS[tab].filter((key) => ["idle", "error"].includes(get()[key].status));
      await Promise.all(missing.map((key) => load(key, engineWorker)));
    },
  };
});

/** 盤面を見張り、変わったら前の答えを捨てて求め直します。戻り値は、見張りをやめる関数です。 */
export const startAdvisorSync = (): (() => void) => {
  let timer: ReturnType<typeof setTimeout> | undefined;
  // 手を打つと「操作の終わり」に続けて盤面の同期が走る。エンジンは 1 つずつ答えるので、
  // 助言の計算を後に並べて、画面の更新を待たせないようにする
  const refreshLater = () => {
    clearTimeout(timer);
    timer = setTimeout(() => void useAdvisorStore.getState().refresh(), 0);
  };

  const unsubscribe = useGameStore.subscribe((game, previous) => {
    const boardChanged =
      game.unitData !== previous.unitData ||
      game.propertyData !== previous.propertyData ||
      game.turnInfo !== previous.turnInfo;
    if (boardChanged) {
      useAdvisorStore.setState((state) => ({
        ...noAnswers(),
        revision: state.revision + 1,
        hovered: null,
        pinned: state.pinned && stillThere(state.pinned, noAnswers()) ? state.pinned : null,
      }));
    }
    if (boardChanged || (canAsk(game) && !canAsk(previous))) refreshLater();
  });
  refreshLater();

  return () => {
    clearTimeout(timer);
    unsubscribe();
  };
};
