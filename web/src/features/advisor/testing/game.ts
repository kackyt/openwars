/**
 * @file game.ts
 * @description テストで、実際の盤面の対局を画面に出している状態を作る補助。
 */
import type { Remote } from "comlink";
import { vi } from "vitest";
import { useGameStore } from "../../../store/gameStore";
import type { EngineWorker } from "../../../worker/engineWorker";
import { useAdvisorStore } from "../store/advisorStore";
import { useExecutionStore } from "../store/executionStore";
import type { Scene } from "./fixtures";

/** 盤面の版の始まり */
export const FIRST_VERSION = 7;

/** 助言の問い合わせと手の実行、盤面の同期に答えるエンジンの代わり。呼ばれた回数を数えられる */
export const fakeEngine = (scene: Scene) => {
  /** 手を実行するたびに 1 進む盤面の版 */
  let version = FIRST_VERSION;
  return {
    advisorCandidates: vi.fn(
      async (_limit: number): Promise<unknown> => ({
        board_version: version,
        candidates: scene.candidates,
      }),
    ),
    advisorAnalyze: vi.fn(
      async (): Promise<unknown> => ({ board_version: version, analysis: scene.analysis }),
    ),
    advisorStrategy: vi.fn(
      async (): Promise<unknown> => ({ board_version: version, strategy: scene.strategy }),
    ),
    advisorCompare: vi.fn(
      async (moves: unknown[]): Promise<unknown> => ({
        board_version: version,
        moves: scene.comparison.slice(0, moves.length),
      }),
    ),
    advisorUnits: vi.fn(
      async (_request: unknown): Promise<unknown> => ({
        units: [{ type: "infantry", name: "軽歩兵", cost: 1000 }],
      }),
    ),
    getProducibleUnits: vi.fn(async (_x: number, _y: number) => [
      { type: "infantry", name: "軽歩兵", cost: 1000 },
    ]),
    getLoadedUnits: vi.fn(async (_id: string): Promise<{ id: string; type: string }[]> => []),
    /** 版を確かめて、盤面を 1 つ進める。部隊の配置は変えない */
    advisorExecute: vi.fn(async (request: unknown): Promise<unknown> => {
      if ((request as { board_version: number }).board_version !== version) {
        return { error: { code: "stale_board", message: "盤面が変わりました" } };
      }
      version += 1;
      return { board_version: version, destroyed: [] };
    }),
    getMap: vi.fn(async () => scene.map),
    getUnits: vi.fn(async () => [...scene.units]),
    getTurnInfo: vi.fn(async () => ({ ...scene.turnInfo })),
    getProperties: vi.fn(async () => [...scene.properties]),
    getTerrainDefs: vi.fn(async () => ({})),
    checkGameOver: vi.fn(async (): Promise<{ winner: number } | null> => null),
  };
};

export type FakeEngine = ReturnType<typeof fakeEngine>;

/** P1 を人間が操作している、`scene` の盤面にする */
export const showScene = (scene: Scene): FakeEngine => {
  const engine = fakeEngine(scene);
  useGameStore.setState({
    ...useGameStore.getInitialState(),
    appState: "playing",
    isEngineReady: true,
    engineWorker: engine as unknown as Remote<EngineWorker>,
    topology: scene.topology,
    mapData: scene.map,
    unitData: scene.units,
    propertyData: scene.properties,
    turnInfo: scene.turnInfo,
  });
  return engine;
};

export const resetAdvisor = () => {
  localStorage.clear();
  useAdvisorStore.setState(useAdvisorStore.getInitialState(), true);
  useExecutionStore.setState(useExecutionStore.getInitialState(), true);
};

/** 予約した問い合わせと、その答えの反映が終わるまで待つ */
export const settle = async () => {
  for (let i = 0; i < 5; i++) await new Promise((resolve) => setTimeout(resolve, 0));
};
