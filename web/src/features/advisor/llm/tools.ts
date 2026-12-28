/**
 * @file tools.ts
 * @description LLM に渡す tool の定義と、呼ばれたときの処理。
 * 盤面を変える tool は渡しません。
 */
import type { Remote } from "comlink";
import {
  FACTION_BLUE,
  FACTION_GREEN,
  PHASE_P1,
  PRODUCIBLE_TERRAINS,
  UNIT_MAP,
} from "../../../constants/mappings";
import { type GameState, useGameStore } from "../../../store/gameStore";
import type { EngineWorker } from "../../../worker/engineWorker";
import {
  AdvisorQueryError,
  queryAnalysis,
  queryCandidates,
  queryCompare,
  queryStrategy,
} from "../api";
import type { BoardView } from "../overlay/model";
import { canQueryEngine, useAdvisorStore } from "../store/advisorStore";
import type { ComparedMove, MoveInput, ProposedMove } from "../types";
import type { ToolDefinition } from "./client";
import { analysisForLlm, candidateForLlm, type Situation, strategyForLlm, toJson } from "./view";

export const OFFER_CHOICES = "offer_choices";

const cell = {
  type: "object",
  properties: { x: { type: "integer" }, y: { type: "integer" } },
  required: ["x", "y"],
};
const unitId = (description: string) => ({ type: "string", description });
const unitTypes = Object.entries(UNIT_MAP)
  .map(([code, name]) => `${code}=${name}`)
  .join("、");

const define = (name: string, description: string, properties: object = {}, required = [""]) => ({
  type: "function" as const,
  function: {
    name,
    description,
    parameters: { type: "object", properties, required: required.filter(Boolean) },
  },
});

export const TOOLS: ToolDefinition[] = [
  define(
    "get_board_analysis",
    "今の盤面を調べる。両軍の形勢、次の敵手番の危険（部隊と拠点）、攻撃範囲外への退避手（retreats）、この手番の好機、全部隊と全拠点の一覧（ID と座標）を返す。",
  ),
  define(
    "get_candidates",
    "勧める手の候補を返す。1 番目は手番全体のおすすめで、防御効果の順ではない。判断の理由が付く。各手に move_id と、ルールから計算した事実が付く。",
  ),
  define(
    "compare_moves",
    "2〜4 手を同じ項目で比べる。プレイヤーが考えた手も比べられる。合法でない手には理由（illegal）が返る。",
    {
      moves: {
        type: "array",
        minItems: 1,
        maxItems: 4,
        items: {
          type: "object",
          description:
            "前の答えの move_id だけを書くか、kind と、その kind に要る項目を書く。" +
            "wait と capture は unit と to。attack、supply、merge は unit と to と target。" +
            "load は unit と to と transport。drop は unit と to と cargo と drop_to。" +
            "produce は site と unit_type。to は移動先で、動かないなら今いるマス。",
          properties: {
            move_id: { type: "string", description: "前の答えにある手の番号" },
            kind: {
              type: "string",
              enum: ["wait", "attack", "capture", "supply", "merge", "load", "drop", "produce"],
            },
            unit: unitId("行動する自軍部隊の ID"),
            to: { ...cell, description: "移動先のマス" },
            target: unitId("攻撃、補給、合流の相手の部隊の ID"),
            transport: unitId("乗り込む輸送部隊の ID"),
            cargo: unitId("降ろす部隊の ID"),
            drop_to: { ...cell, description: "降ろすマス" },
            site: { ...cell, description: "生産する施設のマス" },
            unit_type: { type: "string", description: `作る兵種。${unitTypes}` },
          },
        },
      },
    },
    ["moves"],
  ),
  define(
    "get_strategy",
    "おすすめの、数手番先までの方針を返す。攻める場所（attack）、勝ち筋、進路別の増援需要と要所周辺の両軍の部隊数（routes）、取る拠点、守る拠点、生産の計画、前の手番からの変化。" +
      "取る拠点と守る拠点は、特に重要なものだけ。ほかの拠点へ向かう部隊は assignments にある。",
  ),
  define(
    "get_unit_info",
    "兵種の値段、移動、燃料、射程、占領、積める部隊を返す。against を書くと、その相手への基礎ダメージも返す。" +
      `兵種は ${unitTypes}`,
    {
      types: { type: "array", items: { type: "string" }, description: "調べる兵種" },
      against: { type: "array", items: { type: "string" }, description: "相性を知りたい相手" },
    },
    ["types"],
  ),
  define(
    OFFER_CHOICES,
    "返答の最後に、プレイヤーが次に選べる選択肢を 2〜4 個出す。返答の本文と一緒に呼ぶ。",
    {
      choices: {
        type: "array",
        minItems: 2,
        maxItems: 4,
        items: {
          type: "object",
          properties: {
            kind: {
              type: "string",
              enum: ["question", "compare", "show"],
              description:
                "question は次の質問、compare は手の比較（move_ids が要る）、show は画面の欄か候補の表示（tab が要る）",
            },
            label: { type: "string", description: "ボタンに出す 20 字以内の文" },
            prompt: { type: "string", description: "question で、送る質問の全文" },
            move_ids: { type: "array", items: { type: "string" } },
            tab: { type: "string", enum: ["recommend", "strategy"] },
            move_id: { type: "string", description: "show で、選んで見せる候補" },
          },
          required: ["kind", "label"],
        },
      },
    },
    ["choices"],
  ),
];

/** 答えに出てきた手。番号から引けるように覚えておく */
export interface NamedMove {
  move: ProposedMove;
  label: string;
}

export interface ToolOutcome {
  /** LLM に返す JSON */
  content: string;
  /** 答えに出てきた手。鍵は move_id */
  moves: Record<string, NamedMove>;
  comparison: ComparedMove[] | null;
}

const outcome = (value: unknown, extra: Partial<ToolOutcome> = {}): ToolOutcome => ({
  content: toJson(value),
  moves: {},
  comparison: null,
  ...extra,
});
const failure = (code: string, message: string) => outcome({ error: { code, message } });

export const boardOf = (game: GameState): BoardView => ({
  units: game.unitData,
  properties: game.propertyData,
  faction: game.turnInfo?.phase === PHASE_P1 ? FACTION_GREEN : FACTION_BLUE,
});

const parseArguments = (text: string): Record<string, unknown> | null => {
  try {
    const value: unknown = JSON.parse(text.trim() || "{}");
    return value && typeof value === "object" ? (value as Record<string, unknown>) : null;
  } catch {
    return null;
  }
};

/** LLM が書いた手を、エンジンへ渡す形に整えます。合法かどうかはエンジンが確かめます。 */
const toMoveInput = (raw: unknown): MoveInput | null => {
  if (!raw || typeof raw !== "object") return null;
  const { move_id: moveId, ...rest } = raw as Record<string, unknown>;
  if (typeof moveId === "string" && moveId) return { move_id: moveId };
  const move = Object.fromEntries(
    Object.entries(rest)
      // 使わない項目に null を書くモデルがある
      .filter(([, value]) => value !== null && value !== undefined)
      // 部隊の ID を数値で書くモデルがある
      .map(([key, value]) => [key, typeof value === "number" ? String(value) : value]),
  );
  return typeof move.kind === "string" ? (move as unknown as ProposedMove) : null;
};

/** おすすめと退避手のどちらも、回答の札から同じ盤面の手を参照できるようにする。 */
const namedMoves = (moves: (NamedMove & { move_id: string })[]) =>
  Object.fromEntries(moves.map(({ move_id, move, label }) => [move_id, { move, label }]));

const candidatesTool = async (worker: Remote<EngineWorker>) => {
  const { value: candidates } = await queryCandidates(worker);
  return outcome(candidates.map(candidateForLlm), { moves: namedMoves(candidates) });
};

const compareTool = async (worker: Remote<EngineWorker>, args: Record<string, unknown>) => {
  const inputs = Array.isArray(args.moves) ? args.moves.map(toMoveInput) : [];
  const moves = inputs.filter((input): input is MoveInput => input !== null);
  if (moves.length === 0 || moves.length < inputs.length) {
    return failure("invalid_request", "moves に、比べる手を 1〜4 個書いてください");
  }
  const { value: comparison } = await queryCompare(worker, moves);
  // 番号で渡した手は、前の答えで覚えている。質問に添えた画面の手だけは、画面の候補から引く
  const onScreen = useAdvisorStore.getState().candidates.value ?? [];
  // 答えは依頼と同じ順に並ぶ
  const named = comparison.flatMap(({ move_id, label }, i) => {
    const input = moves[i];
    const move =
      input && "move_id" in input
        ? onScreen.find((candidate) => candidate.move_id === input.move_id)?.move
        : input;
    return move_id && move ? [[move_id, { move, label }] as const] : [];
  });
  return outcome(comparison, { comparison, moves: Object.fromEntries(named) });
};

/** 手番の軍の資金、今作れる部隊、輸送部隊の積み荷を集めます。 */
const situationOf = async (worker: Remote<EngineWorker>, game: GameState): Promise<Situation> => {
  const board = boardOf(game);
  const production = new Map<string, Situation["production"][number]>();
  for (const { x, y, type, owner } of board.properties) {
    if (owner !== board.faction || !PRODUCIBLE_TERRAINS.includes(type)) continue;
    const units = await worker.getProducibleUnits(x, y);
    if (units.length === 0) continue;
    const key = units.map((unit) => unit.type).join();
    const group = production.get(key) ?? { sites: [], units };
    group.sites.push(`${x},${y}`);
    production.set(key, group);
  }
  const cargo: Situation["cargo"] = {};
  for (const unit of board.units) {
    if (unit.faction !== board.faction || unit.is_loaded) continue;
    const loaded = await worker.getLoadedUnits(unit.id);
    if (loaded.length > 0) cargo[unit.id] = loaded.map(({ id }) => id);
  }
  return {
    turn: game.turnInfo?.turn ?? 0,
    funds: game.turnInfo?.funds ?? 0,
    production: [...production.values()],
    cargo,
  };
};

const analysisOf = async (worker: Remote<EngineWorker>, game: GameState) =>
  analysisForLlm(
    (await queryAnalysis(worker)).value,
    boardOf(game),
    await situationOf(worker, game),
  );

/** LLM が呼んだ tool を実行します。失敗しても例外にせず、LLM が読める理由を返します。 */
export const runTool = async (name: string, argumentsText: string): Promise<ToolOutcome> => {
  const args = parseArguments(argumentsText);
  if (!args) return failure("invalid_request", "引数の JSON を読めません");
  const game = useGameStore.getState();
  const { engineWorker } = game;
  // 敵の手番中に問い合わせると、敵 AI の計算に割り込む
  if (!engineWorker || !canQueryEngine(game)) {
    return failure("enemy_turn", "敵の手番中か決着後なので、盤面を調べられません");
  }
  try {
    switch (name) {
      case "get_board_analysis": {
        const analysis = await analysisOf(engineWorker, game);
        return outcome(analysis, { moves: namedMoves(analysis.retreats) });
      }
      case "get_candidates":
        return await candidatesTool(engineWorker);
      case "compare_moves":
        return await compareTool(engineWorker, args);
      case "get_strategy":
        return outcome(strategyForLlm((await queryStrategy(engineWorker)).value));
      case "get_unit_info":
        return outcome(await engineWorker.advisorUnits(args));
      default:
        return failure("invalid_request", `知らない tool です: ${name}`);
    }
  } catch (error) {
    if (error instanceof AdvisorQueryError) return failure(error.code, error.message);
    return failure("engine_error", "エンジンが答えられませんでした");
  }
};

/**
 * tool に対応しないモデルへ、質問に添えて渡す盤面の情報。敵の手番中などは null。
 * 3 つの答えを順に求めるので、途中で手番や盤面が変わったら、そこでやめる。
 * 続けると、敵の盤面で敵の V4 の計画を聞いてしまう。
 */
export const boardSnapshot = async (): Promise<ToolOutcome | null> => {
  const { engineWorker } = useGameStore.getState();
  const { revision } = useAdvisorStore.getState();
  const isSameBoard = () =>
    canQueryEngine(useGameStore.getState()) && useAdvisorStore.getState().revision === revision;
  if (!engineWorker || !isSameBoard()) return null;
  const game = useGameStore.getState();

  const candidates = await candidatesTool(engineWorker);
  if (!isSameBoard()) return null;
  const analysis = await analysisOf(engineWorker, game);
  if (!isSameBoard()) return null;
  const strategy = strategyForLlm((await queryStrategy(engineWorker)).value);
  if (!isSameBoard()) return null;
  // 兵種を調べる tool がないので、盤面にある兵種と作れる兵種の性能を添える
  const types = [
    ...new Set([
      ...analysis.units.map(({ type }) => type),
      ...analysis.production.flatMap(({ units }) => units.map(({ type }) => type)),
    ]),
  ];
  const specs = await engineWorker.advisorUnits({ types, against: types });
  return {
    ...candidates,
    moves: { ...candidates.moves, ...namedMoves(analysis.retreats) },
    content: `候補: ${candidates.content}\n盤面分析: ${toJson(analysis)}\n戦略: ${toJson(strategy)}\n兵種: ${toJson(specs)}`,
  };
};
