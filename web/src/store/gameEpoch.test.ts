import type { Remote } from "comlink";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { createDefaultPlayerSettings } from "../types/player";
import type { EngineWorker } from "../worker/engineWorker";

/** Worker の中のエンジンの代わり。どの対局でも、P1 の 1 ターン目を返す */
const engine = {
  init: async () => undefined,
  importSaveData: async () => undefined,
  reapplyNormalizedPlayerAiVersions: async () => ({ 1: "V4" as const, 2: "V4" as const }),
  getMap: async () => [["plains"]],
  getUnits: async () => [],
  getTurnInfo: async () => ({ turn: 1, phase: "P1", funds: 0 }),
  getProperties: async () => [],
  getTerrainDefs: async () => ({}),
  checkGameOver: async () => null,
} satisfies Partial<EngineWorker>;

vi.mock("comlink", () => ({
  wrap: () =>
    // new した結果として、上のエンジンを返す
    function EngineClass() {
      return engine;
    },
}));

import { useGameStore } from "./gameStore";

const SAVE = `OPWS1.${btoa(JSON.stringify({ map_topology: "Hex" }))}.signature`;

describe("対局の通し番号", () => {
  beforeEach(() => {
    localStorage.setItem("openwars_save_slot_1", SAVE);
    useGameStore.setState({
      ...useGameStore.getInitialState(),
      engineWorker: engine as unknown as Remote<EngineWorker>,
    });
  });

  const store = () => useGameStore.getState();

  it.each([
    ["新しい対局", () => store().initEngine("map_1", "hex", createDefaultPlayerSettings())],
    ["タイトル画面からの読み込み", () => store().initAndLoadSaveString(SAVE)],
    ["スロットの読み込み", () => store().loadGame(1)],
    ["ファイルの読み込み", () => store().uploadSaveData(new File([SAVE], "a.sav"))],
  ])("%sで 1 つ進む", async (_, start) => {
    const before = store().gameEpoch;
    await start();
    expect(store().gameEpoch).toBe(before + 1);
    expect(store().turnInfo?.phase).toBe("P1");
  });

  it("盤面の同期では進まない", async () => {
    const before = store().gameEpoch;
    await store().syncGameState();
    expect(store().gameEpoch).toBe(before);
  });
});
