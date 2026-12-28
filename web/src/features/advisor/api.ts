/**
 * @file api.ts
 * @description Worker の中のエンジンに、助言を問い合わせ、許可された手を実行させます。
 */
import type { Remote } from "comlink";
import type { EngineWorker } from "../../worker/engineWorker";
import type {
  AdvisorErrorCode,
  BoardAnalysis,
  Candidate,
  ComparedMove,
  MoveInput,
  ProposedMove,
  Strategy,
} from "./types";

/** 候補一覧の既定の件数。1 番目が V4 の提案 */
const DEFAULT_CANDIDATES = 5;

/** エンジンが問い合わせに応えられなかったこと。message は画面に出せる日本語 */
export class AdvisorQueryError extends Error {
  readonly code: AdvisorErrorCode;

  constructor(code: AdvisorErrorCode, message: string) {
    super(message);
    this.name = "AdvisorQueryError";
    this.code = code;
  }
}

/** エンジンの答えと、そのときの盤面の版。版は、答えにある手を実行するときに要る */
export interface Answered<T> {
  value: T;
  version: number;
}

/** 答えから `key` の中身と版を取り出します。断られたら AdvisorQueryError を投げます。 */
const unwrap = <T>(answer: unknown, key: string): Answered<T> => {
  const { error, ...rest } = answer as {
    error?: { code: AdvisorErrorCode; message: string };
    [key: string]: unknown;
  };
  if (error) throw new AdvisorQueryError(error.code, error.message);
  return { value: rest[key] as T, version: rest.board_version as number };
};

/** 手番の軍から見た今の盤面の分析。 */
export const queryAnalysis = async (worker: Remote<EngineWorker>) =>
  unwrap<BoardAnalysis>(await worker.advisorAnalyze(), "analysis");

/** V4 の数手番先までの方針。 */
export const queryStrategy = async (worker: Remote<EngineWorker>) =>
  unwrap<Strategy>(await worker.advisorStrategy(), "strategy");

/**
 * 上位の候補。1 番目が V4 の提案で、ほかは採点のある手だけです。画面も LLM もこの一覧を使います。
 * 生産で添えられるほかの兵種は、費用の順に並べただけで勧める根拠がないので、除きます。
 */
export const queryCandidates = async (
  worker: Remote<EngineWorker>,
  limit: number = DEFAULT_CANDIDATES,
): Promise<Answered<Candidate[]>> => {
  const { value, version } = unwrap<Candidate[]>(
    await worker.advisorCandidates(limit),
    "candidates",
  );
  return { value: value.filter(({ rank, score }) => rank === 1 || score != null), version };
};

/** 1〜4 手を、同じ項目で並べて比べます。 */
export const queryCompare = async (worker: Remote<EngineWorker>, moves: MoveInput[]) =>
  unwrap<ComparedMove[]>(await worker.advisorCompare(moves), "moves");

/**
 * `version` の盤面で見た手を実行し、撃破された部隊の ID を返します。
 * 盤面が変わっていたら、エンジンは何も動かさずに断ります。
 */
export const executeMove = async (
  worker: Remote<EngineWorker>,
  move: ProposedMove,
  version: number,
): Promise<string[]> =>
  unwrap<string[]>(await worker.advisorExecute({ move, board_version: version }), "destroyed")
    .value;
