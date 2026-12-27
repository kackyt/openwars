/**
 * @file api.ts
 * @description Worker の中のエンジンに、助言を問い合わせます。
 */
import type { Remote } from "comlink";
import type { EngineWorker } from "../../worker/engineWorker";
import type {
  AdvisorErrorCode,
  BoardAnalysis,
  Candidate,
  ComparedMove,
  MoveInput,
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

/** 答えから `key` の中身を取り出します。断られたら AdvisorQueryError を投げます。 */
const unwrap = <T>(answer: unknown, key: string): T => {
  const { error, ...rest } = answer as {
    error?: { code: AdvisorErrorCode; message: string };
    [key: string]: unknown;
  };
  if (error) throw new AdvisorQueryError(error.code, error.message);
  return rest[key] as T;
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
) =>
  unwrap<Candidate[]>(await worker.advisorCandidates(limit), "candidates").filter(
    ({ rank, score }) => rank === 1 || score != null,
  );

/** 1〜4 手を、同じ項目で並べて比べます。 */
export const queryCompare = async (worker: Remote<EngineWorker>, moves: MoveInput[]) =>
  unwrap<ComparedMove[]>(await worker.advisorCompare(moves), "moves");
