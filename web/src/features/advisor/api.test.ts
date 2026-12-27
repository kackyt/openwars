import type { Remote } from "comlink";
import { describe, expect, it, vi } from "vitest";
import type { EngineWorker } from "../../worker/engineWorker";
import {
  AdvisorQueryError,
  queryAnalysis,
  queryCandidates,
  queryCompare,
  queryStrategy,
} from "./api";
import { smallMap } from "./testing/fixtures";

const asWorker = (worker: Partial<EngineWorker>) => worker as unknown as Remote<EngineWorker>;

describe("助言の問い合わせ", () => {
  it("答えの中身だけを取り出す", async () => {
    const worker = asWorker({
      advisorCandidates: async () => ({ board_version: 3, candidates: smallMap.candidates }),
      advisorAnalyze: async () => ({ board_version: 3, analysis: smallMap.analysis }),
      advisorStrategy: async () => ({ board_version: 3, strategy: smallMap.strategy }),
      advisorCompare: async () => ({ board_version: 3, moves: smallMap.comparison }),
    });
    expect((await queryCandidates(worker))[0].rank).toBe(1);
    expect((await queryAnalysis(worker)).own.player).toBe(1);
    expect((await queryStrategy(worker)).victory.status).toBe("planned");
    expect(await queryCompare(worker, [{ move_id: "3:0" }])).toHaveLength(3);
  });

  it("候補は、件数を省くと 5 件を求める", async () => {
    const advisorCandidates = vi.fn(async () => ({ candidates: [] }));
    await queryCandidates(asWorker({ advisorCandidates }));
    expect(advisorCandidates).toHaveBeenCalledWith(5);
  });

  it("候補は、おすすめと採点のある手だけにする", async () => {
    const [first] = smallMap.candidates;
    const ranksOf = async (scores: (number | null)[]) => {
      const candidates = scores.map((score, i) => ({ ...first, rank: i + 1, score }));
      const worker = asWorker({ advisorCandidates: async () => ({ candidates }) });
      return (await queryCandidates(worker)).map(({ rank }) => rank);
    };
    // 作戦で決めた手。ほかの部隊の手には採点がある
    expect(await ranksOf([null, 30, 20])).toEqual([1, 2, 3]);
    // 生産。ほかの兵種は費用の順に並んでいるだけ
    expect(await ranksOf([null, null, null])).toEqual([1]);
    expect(await ranksOf([30, 20, 0])).toEqual([1, 2, 3]);
  });

  it("エンジンが断った理由を、種類と文の付いた例外にする", async () => {
    const worker = asWorker({
      advisorAnalyze: async () => ({
        error: { code: "game_over", message: "対局が終わっています", board_version: 9 },
      }),
    });
    const error = await queryAnalysis(worker).catch((e: unknown) => e);
    expect(error).toBeInstanceOf(AdvisorQueryError);
    expect(error).toMatchObject({ code: "game_over", message: "対局が終わっています" });
  });
});
