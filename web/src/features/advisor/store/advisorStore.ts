/**
 * @file advisorStore.ts
 * @description 助言サイドバーの状態。開閉、見ている欄、選んだ対象と、エンジンの答えを持ちます。
 */
import type { Remote } from "comlink";
import { create } from "zustand";
import { type GameState, useGameStore } from "../../../store/gameStore";
import { isAiPhase } from "../../../types/player";
import type { EngineWorker } from "../../../worker/engineWorker";
import { queryAnalysis, queryCandidates, queryCompare, queryStrategy } from "../api";
import type { Ref } from "../llm/reply";
import { moveKey, sameCell, sameMove } from "../moves";
import { ALL_LAYERS, type StrategyLayers } from "../overlay/strategy";
import type { ThreatStyle } from "../overlay/threat";
import type {
  BoardAnalysis,
  Candidate,
  Cell,
  ComparedMove,
  MoveFacts,
  ProposedMove,
  Strategy,
} from "../types";

const OPEN_KEY = "openwars_advisor_open";
/** 会話の欄の高さ (px) の初期値と下限、窓の高さに対する上限 */
const CHAT_HEIGHT = 318;
const MIN_CHAT_HEIGHT = 150;
const MAX_CHAT_RATIO = 0.7;
/** 一度に比べられる手の数。エンジンの上限と同じ */
const MAX_COMPARED = 4;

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

/** 盤面が変わると捨てるもの */
interface BoardBound extends Answers {
  /** 比べるために選んだ手 */
  compareList: ProposedMove[];
  comparison: Loadable<ComparedMove[]>;
  /** 手ごとの事実。鍵は moveKey */
  moveFacts: Record<string, MoveFacts>;
}

interface AdvisorState extends BoardBound {
  open: boolean;
  tab: AdvisorTab;
  /** 押して選んだ対象。会話の対象にもなる */
  pinned: AdvisorTarget | null;
  /** pinned を選んだときの revision */
  pinnedRevision: number;
  /** 触れている対象。離すと pinned の表示に戻る */
  hovered: AdvisorTarget | null;
  /** 盤面が変わるたびに 1 進む番号。違う番号のときの答えは使わない */
  revision: number;
  /**
   * 次に印を描くときに、見る範囲を合わせるか。focus は倍率も変え、reveal は見えないときだけ動かす。
   * reply は、返答が触れた場所だけを、見えないときに見せる
   */
  cameraRequest: "focus" | "reveal" | "reply" | null;
  /** 戦略の欄で、マップに出す種類 */
  strategyLayers: StrategyLayers;
  threatStyle: ThreatStyle;
  /** 最後の返答が触れた部隊、拠点、手。見ている欄の表示に重ねる */
  replyRefs: Ref[];
  /** 触れている札。触れている間は、これだけを重ねる */
  touchedRef: Ref | null;
  chatFolded: boolean;
  chatHeight: number;

  setOpen: (open: boolean) => void;
  setTab: (tab: AdvisorTab) => void;
  pin: (target: AdvisorTarget | null) => void;
  hover: (target: AdvisorTarget | null) => void;
  /** 比べる手に加えるか、外す。2 手以上になると比べる */
  toggleCompare: (move: ProposedMove) => void;
  /** 比べた答えの、手ごとの事実を覚える */
  rememberFacts: (moves: ProposedMove[], answers: ComparedMove[]) => void;
  clearCameraRequest: () => void;
  toggleStrategyLayer: (layer: keyof StrategyLayers) => void;
  setThreatStyle: (style: ThreatStyle) => void;
  showRefs: (refs: Ref[]) => void;
  touchRef: (ref: Ref | null) => void;
  setChatFolded: (folded: boolean) => void;
  setChatHeight: (height: number) => void;
  /** 見ている欄に要る答えのうち、今の盤面のものがないものを求める */
  refresh: () => Promise<void>;
}

const idle = <T>(): Loadable<T> => ({ status: "idle", value: null, message: null });
const noAnswers = (): Answers => ({ candidates: idle(), analysis: idle(), strategy: idle() });
const forNewBoard = (): BoardBound => ({
  ...noAnswers(),
  compareList: [],
  comparison: idle(),
  moveFacts: {},
});

/** 返答の強調は、盤面、欄、選んだ対象のどれかが変わったら消す */
const noRefs = { replyRefs: [], touchedRef: null };

const messageOf = (error: unknown) => (error instanceof Error ? error.message : String(error));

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
  // エンジンが先に敵の手番へ移っていると、敵の側から見た答えが返る
  !game.endingTurn &&
  game.interactionState !== "ai_thinking";

/** 見ている欄に要る答えが、すべて届いたか。断られたものも、届いたものとする */
export const isTabAnswered = (state: Answers & { tab: AdvisorTab }): boolean =>
  NEEDS[state.tab].every((key) => ["ready", "error"].includes(state[key].status));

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
      const listed: { at: Cell }[] = [
        ...(planned.status === "planned" ? planned.value : []),
        ...others,
        // 脅威の欄の一覧は、戦略でなく盤面分析から作っている
        ...(target.kind === "defense" ? (state.analysis.value?.property_threats ?? []) : []),
      ];
      return listed.some(({ at }) => sameCell(at, target.at));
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
      answer = { status: "error", value: null, message: messageOf(error) };
    }
    // 待っている間に盤面が変わっていたら、前の盤面の答えなので捨てる
    if (get().revision !== revision) return;
    put(answer);
    if (key === "candidates") {
      const known = get().candidates.value ?? [];
      set((state) => ({
        moveFacts: {
          ...state.moveFacts,
          ...Object.fromEntries(known.map(({ move, facts }) => [moveKey(move), facts])),
        },
      }));
    }
    const { pinned, pinnedRevision } = get();
    // 今の盤面で選んだものは確かめない。LLM が比べた手のように、一覧にない手も選べる
    const carriedOver = pinnedRevision !== revision;
    if (pinned && carriedOver && !stillThere(pinned, get())) set({ pinned: null });
  };

  /** 手を比べて、事実を覚えます。盤面が変わっていたら null を返します。 */
  const compare = async (moves: ProposedMove[]): Promise<ComparedMove[] | null> => {
    const { engineWorker } = useGameStore.getState();
    const { revision } = get();
    if (!engineWorker) return null;
    const answers = await queryCompare(engineWorker, moves);
    if (get().revision !== revision) return null;
    get().rememberFacts(moves, answers);
    return answers;
  };

  return {
    ...forNewBoard(),
    open: loadOpen(),
    tab: "recommend",
    pinned: null,
    pinnedRevision: 0,
    hovered: null,
    revision: 0,
    cameraRequest: null,
    strategyLayers: ALL_LAYERS,
    threatStyle: "outline",
    replyRefs: [],
    touchedRef: null,
    chatFolded: false,
    chatHeight: CHAT_HEIGHT,

    setOpen: (open) => {
      saveOpen(open);
      set({ open, hovered: null, touchedRef: null, cameraRequest: open ? "reveal" : null });
      void get().refresh();
    },

    setTab: (tab) => {
      set({ tab, pinned: null, hovered: null, ...noRefs, cameraRequest: "focus" });
      void get().refresh();
    },

    pin: (pinned) => {
      set({ pinned, pinnedRevision: get().revision, ...noRefs });
      if (pinned?.kind !== "move" || get().moveFacts[moveKey(pinned.move)]) return;
      if (!canAsk(useGameStore.getState())) return;
      // 事実がなくても、手の動きは示せる。断られても画面のほかの部分は変えない
      compare([pinned.move]).catch((error) => console.warn("手の事実を求められません:", error));
    },

    hover: (hovered) => set({ hovered }),

    toggleCompare: (move) => {
      const { compareList } = get();
      const others = compareList.filter((other) => !sameMove(other, move));
      const next = others.length < compareList.length ? others : [...compareList, move];
      if (next.length > MAX_COMPARED) return;
      if (next.length < 2) {
        set({ compareList: next, comparison: idle() });
        return;
      }
      set({ compareList: next, comparison: { status: "loading", value: null, message: null } });
      // 待っている間に選び方が変わったら、その答えは使わない
      const put = (comparison: Loadable<ComparedMove[]>) => {
        if (get().compareList === next) set({ comparison });
      };
      compare(next)
        .then((value) => value && put({ status: "ready", value, message: null }))
        .catch((error) => put({ status: "error", value: null, message: messageOf(error) }));
    },

    rememberFacts: (moves, answers) =>
      set((state) => ({
        moveFacts: {
          ...state.moveFacts,
          ...Object.fromEntries(
            answers.flatMap(({ facts }, i) => (facts ? [[moveKey(moves[i]), facts]] : [])),
          ),
        },
      })),

    clearCameraRequest: () => set({ cameraRequest: null }),

    setThreatStyle: (threatStyle) => set({ threatStyle }),

    showRefs: (replyRefs) =>
      set((state) => ({
        replyRefs,
        touchedRef: null,
        cameraRequest: replyRefs.length > 0 ? "reply" : state.cameraRequest,
      })),
    touchRef: (touchedRef) => set({ touchedRef }),
    setChatFolded: (chatFolded) => set({ chatFolded }),
    setChatHeight: (height) =>
      set({
        chatHeight: Math.max(
          MIN_CHAT_HEIGHT,
          Math.min(window.innerHeight * MAX_CHAT_RATIO, height),
        ),
      }),

    toggleStrategyLayer: (layer) =>
      set(({ strategyLayers }) => ({
        strategyLayers: { ...strategyLayers, [layer]: !strategyLayers[layer] },
      })),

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
    // 別の対局の部隊は、ID が同じでも別の部隊
    if (game.gameEpoch !== previous.gameEpoch) {
      useAdvisorStore.setState({ pinned: null, hovered: null, ...noRefs });
    }
    const boardChanged =
      game.unitData !== previous.unitData ||
      game.propertyData !== previous.propertyData ||
      game.turnInfo !== previous.turnInfo;
    if (boardChanged) {
      useAdvisorStore.setState((state) => ({
        ...forNewBoard(),
        revision: state.revision + 1,
        hovered: null,
        ...noRefs,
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
