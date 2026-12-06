import { PHASE_P1, PHASE_P2 } from "../constants/mappings";

export type PlayerId = 1 | 2;

/**
 * Web UIから選択可能なAIバージョンのマスター定義。
 * バージョンの追加・削除・表示ラベル変更はここだけを修正する。
 */
export const AI_VERSION_OPTIONS = [
  { value: "V1", label: "簡単" },
  { value: "V3", label: "普通" },
  { value: "V4", label: "最強AI" },
  { value: "V100", label: "オリジナルIQ100" },
  { value: "V200", label: "オリジナルIQ200" },
] as const;

export type WebAiVersion = (typeof AI_VERSION_OPTIONS)[number]["value"];
export type LoadedAiVersion = WebAiVersion | "V2";
export type PlayerControlMode = "human" | "ai";

export const HUMAN_MENU_VALUE = "human" as const;
export type PlayerMenuValue = typeof HUMAN_MENU_VALUE | WebAiVersion;

export interface PlayerMenuOption {
  value: PlayerMenuValue;
  label: string;
}

export interface PlayerSetting {
  controlMode: PlayerControlMode;
  /** Human操作中も、次にAIへ切り替える場合のバージョンを保持する。 */
  aiVersion: WebAiVersion;
}

export type PlayerSettings = Record<PlayerId, PlayerSetting>;
export type WorkerPlayerAiVersionsDto = Record<PlayerId, WebAiVersion>;
export type LoadedPlayerAiVersionsDto = Record<string, LoadedAiVersion | undefined>;

export const DEFAULT_AI_VERSION: WebAiVersion = "V4";
export const FALLBACK_LOADED_AI_VERSION: WebAiVersion = "V3";

export const PLAYER_IDS: readonly PlayerId[] = [1, 2];
export const PLAYER_MENU_OPTIONS: readonly PlayerMenuOption[] = [
  { value: HUMAN_MENU_VALUE, label: "Human" },
  ...AI_VERSION_OPTIONS,
];

const isWebAiVersion = (value: string): value is WebAiVersion =>
  AI_VERSION_OPTIONS.some((option) => option.value === value);

export const createDefaultPlayerSettings = (): PlayerSettings => ({
  1: { controlMode: "human", aiVersion: DEFAULT_AI_VERSION },
  2: { controlMode: "ai", aiVersion: DEFAULT_AI_VERSION },
});

export const toWorkerPlayerAiVersions = (
  playerSettings: PlayerSettings,
): WorkerPlayerAiVersionsDto => ({
  1: playerSettings[1].aiVersion,
  2: playerSettings[2].aiVersion,
});

export const normalizeLoadedAiVersion = (version: LoadedAiVersion | undefined): WebAiVersion =>
  version && isWebAiVersion(version) ? version : FALLBACK_LOADED_AI_VERSION;

export const normalizeLoadedPlayerAiVersions = (
  versions: LoadedPlayerAiVersionsDto,
): WorkerPlayerAiVersionsDto => ({
  1: normalizeLoadedAiVersion(versions["1"]),
  2: normalizeLoadedAiVersion(versions["2"]),
});

export const mergeLoadedAiVersions = (
  playerSettings: PlayerSettings,
  versions: WorkerPlayerAiVersionsDto,
): PlayerSettings => ({
  1: { ...playerSettings[1], aiVersion: versions[1] },
  2: { ...playerSettings[2], aiVersion: versions[2] },
});

export const isAiPhase = (phase: string | undefined, playerSettings: PlayerSettings): boolean =>
  (phase === PHASE_P1 && playerSettings[1].controlMode === "ai") ||
  (phase === PHASE_P2 && playerSettings[2].controlMode === "ai");

export const toPlayerMenuValue = (setting: PlayerSetting): PlayerMenuValue =>
  setting.controlMode === "human" ? HUMAN_MENU_VALUE : setting.aiVersion;

export const applyPlayerMenuValue = (
  current: PlayerSetting,
  value: PlayerMenuValue,
): PlayerSetting => {
  if (value === HUMAN_MENU_VALUE) {
    // Humanへ切り替えても、最後に選んだAIバージョンは忘れない。
    return { ...current, controlMode: "human" };
  }
  return {
    controlMode: "ai",
    aiVersion: value,
  };
};
