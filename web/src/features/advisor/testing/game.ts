/**
 * @file game.ts
 * @description テストで、実際の盤面の対局を画面に出している状態を作る補助。
 */
import type { Remote } from "comlink";
import { vi } from "vitest";
import { useGameStore } from "../../../store/gameStore";
import type { EngineWorker } from "../../../worker/engineWorker";
import { useAdvisorStore } from "../store/advisorStore";
import type { Scene } from "./fixtures";

/** 助言の問い合わせにだけ答えるエンジンの代わり。呼ばれた回数を数えられる */
export const fakeEngine = (scene: Scene) => ({
  advisorCandidates: vi.fn(
    async (_limit: number): Promise<unknown> => ({
      candidates: scene.candidates,
    }),
  ),
  advisorAnalyze: vi.fn(async (): Promise<unknown> => ({ analysis: scene.analysis })),
  advisorStrategy: vi.fn(async (): Promise<unknown> => ({ strategy: scene.strategy })),
  advisorCompare: vi.fn(
    async (_moves: unknown[]): Promise<unknown> => ({
      moves: scene.comparison,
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
});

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
};

/** 予約した問い合わせと、その答えの反映が終わるまで待つ */
export const settle = async () => {
  for (let i = 0; i < 5; i++) await new Promise((resolve) => setTimeout(resolve, 0));
};
