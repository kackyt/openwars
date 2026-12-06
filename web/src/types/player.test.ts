import { describe, expect, it } from "vitest";
import {
  AI_VERSION_OPTIONS,
  applyPlayerMenuValue,
  createDefaultPlayerSettings,
  HUMAN_MENU_VALUE,
  isAiPhase,
  mergeLoadedAiVersions,
  normalizeLoadedPlayerAiVersions,
  PLAYER_MENU_OPTIONS,
  toPlayerMenuValue,
  toWorkerPlayerAiVersions,
} from "./player";

describe("player settings helpers", () => {
  it("exposes all public AI versions in the menu without V2", () => {
    const values = PLAYER_MENU_OPTIONS.map((option) => option.value);
    expect(values).toEqual([HUMAN_MENU_VALUE, ...AI_VERSION_OPTIONS.map((option) => option.value)]);
    expect((values as readonly string[]).includes("V2")).toBe(false);
  });

  it("creates the default P1 Human / P2 AI V4 settings", () => {
    expect(createDefaultPlayerSettings()).toEqual({
      1: { controlMode: "human", aiVersion: "V4" },
      2: { controlMode: "ai", aiVersion: "V4" },
    });
  });

  it("converts remembered versions to the Worker DTO independently of control mode", () => {
    expect(
      toWorkerPlayerAiVersions({
        1: { controlMode: "human", aiVersion: "V1" },
        2: { controlMode: "ai", aiVersion: "V4" },
      }),
    ).toEqual({ 1: "V1", 2: "V4" });
  });

  it("normalizes loaded V2 and missing versions to V3 while preserving public versions", () => {
    expect(normalizeLoadedPlayerAiVersions({ 1: "V1", 2: "V2" })).toEqual({
      1: "V1",
      2: "V3",
    });
    expect(normalizeLoadedPlayerAiVersions({ 1: "V4", 2: "V2" })).toEqual({
      1: "V4",
      2: "V3",
    });
    expect(normalizeLoadedPlayerAiVersions({ 1: "V100", 2: "V200" })).toEqual({
      1: "V100",
      2: "V200",
    });
    expect(normalizeLoadedPlayerAiVersions({})).toEqual({ 1: "V3", 2: "V3" });
  });

  it("updates loaded versions without changing Human/AI control modes", () => {
    const current = {
      1: { controlMode: "human", aiVersion: "V3" },
      2: { controlMode: "ai", aiVersion: "V1" },
    } as const;

    expect(mergeLoadedAiVersions(current, { 1: "V4", 2: "V3" })).toEqual({
      1: { controlMode: "human", aiVersion: "V4" },
      2: { controlMode: "ai", aiVersion: "V3" },
    });
  });

  it("keeps the remembered version when switching to Human", () => {
    const human = applyPlayerMenuValue({ controlMode: "ai", aiVersion: "V1" }, HUMAN_MENU_VALUE);

    expect(human).toEqual({ controlMode: "human", aiVersion: "V1" });
    expect(toPlayerMenuValue(human)).toBe(HUMAN_MENU_VALUE);
    expect(applyPlayerMenuValue(human, "V3")).toEqual({
      controlMode: "ai",
      aiVersion: "V3",
    });
    expect(applyPlayerMenuValue(human, "V4")).toEqual({
      controlMode: "ai",
      aiVersion: "V4",
    });
    expect(toPlayerMenuValue({ controlMode: "ai", aiVersion: "V4" })).toBe("V4");
  });

  it("detects AI phases from the typed settings record", () => {
    const settings = createDefaultPlayerSettings();

    expect(isAiPhase("P1", settings)).toBe(false);
    expect(isAiPhase("P2", settings)).toBe(true);
    expect(isAiPhase(undefined, settings)).toBe(false);
  });
});
