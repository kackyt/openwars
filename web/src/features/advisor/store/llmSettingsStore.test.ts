import type { Remote } from "comlink";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { useGameStore } from "../../../store/gameStore";
import type { EngineWorker } from "../../../worker/engineWorker";
import {
  isConfigured,
  loadSettings,
  normalizeBaseUrl,
  PRESETS,
  useLlmSettings,
} from "./llmSettingsStore";

const KEY = "sk-secret-123";
const settings = () => useLlmSettings.getState();

describe("normalizeBaseUrl", () => {
  it.each([
    ["https://api.example.com/v1", "https://api.example.com/v1"],
    ["https://api.example.com/v1/", "https://api.example.com/v1"],
    ["  https://api.example.com/v1/chat/completions ", "https://api.example.com/v1"],
    ["https://api.example.com/v1/chat/completions/", "https://api.example.com/v1"],
    ["https://api.example.com", "https://api.example.com"],
    ["http://localhost:1234/v1", "http://localhost:1234/v1"],
    ["http://127.0.0.1:11434/v1", "http://127.0.0.1:11434/v1"],
  ])("%s を %s に直す", (input, url) => {
    expect(normalizeBaseUrl(input)).toEqual({ ok: true, url });
  });

  it.each([
    ["http://api.example.com/v1"],
    ["http://localhost.evil.example/v1"],
    ["https://user:pass@api.example.com/v1"],
    ["https://api.example.com/v1?key=1"],
    ["ftp://api.example.com"],
    ["javascript:alert(1)"],
    ["api.example.com/v1"],
    [""],
  ])("%s は断る", (input) => {
    expect(normalizeBaseUrl(input).ok).toBe(false);
  });

  it("入力補助の接続先は、すべてそのまま使える", () => {
    expect(PRESETS.map(({ name }) => name)).toEqual(["OpenAI", "OpenRouter", "Vercel AI Gateway"]);
    for (const { baseUrl } of PRESETS) {
      expect(normalizeBaseUrl(baseUrl)).toEqual({ ok: true, url: baseUrl });
    }
  });
});

describe("llmSettingsStore", () => {
  beforeEach(() => {
    localStorage.clear();
    useLlmSettings.setState(useLlmSettings.getInitialState(), true);
    settings().update({ baseUrl: "https://a.example/v1", apiKey: KEY, model: "m" });
  });

  it("接続先、キー、モデルを保存し、次に開いたときに戻す", () => {
    expect(loadSettings()).toEqual({
      baseUrl: "https://a.example/v1",
      apiKey: KEY,
      model: "m",
      toolSupport: true,
    });
  });

  it("接続先のホストが変わると、キーを消す", () => {
    settings().update({ baseUrl: "https://b.example/v1" });
    expect(settings().apiKey).toBe("");
    expect(JSON.stringify({ ...localStorage })).not.toContain(KEY);
  });

  it("ポートと http / https の違いも、別の接続先とみなす", () => {
    settings().update({ baseUrl: "http://localhost:1/v1" });
    settings().update({ apiKey: KEY });
    settings().update({ baseUrl: "http://localhost:2/v1" });
    expect(settings().apiKey).toBe("");
  });

  it("貼り付けた接続先を、使える形に直して保存する", () => {
    settings().update({ baseUrl: " https://a.example/v1/chat/completions " });
    expect(settings()).toMatchObject({ baseUrl: "https://a.example/v1", apiKey: KEY });
  });

  it("同じホストの中でパスを変えても、キーは残る", () => {
    settings().update({ baseUrl: "https://a.example/v2" });
    expect(settings().apiKey).toBe(KEY);
  });

  it("接続先とキーを同時に入れたときは、新しいキーを使う", () => {
    settings().update({ baseUrl: "https://b.example/v1", apiKey: "new" });
    expect(settings().apiKey).toBe("new");
  });

  it("キーだけを削除できる", () => {
    settings().forgetKey();
    expect(settings()).toMatchObject({ apiKey: "", model: "m" });
    expect(JSON.stringify({ ...localStorage })).not.toContain(KEY);
  });

  it.each([
    ["{壊れた"],
    ["null"],
    ['{"baseUrl": 3, "apiKey": {}}'],
    ["[]"],
  ])("保存した中身が %s でも、最初の設定で始まる", (broken) => {
    localStorage.setItem("openwars_llm_settings", broken);
    expect(loadSettings()).toEqual({ baseUrl: "", apiKey: "", model: "", toolSupport: true });
  });

  it("保存できないブラウザでも、開いている間は使える", () => {
    const setItem = vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new DOMException("QuotaExceededError");
    });
    expect(() => settings().update({ model: "other" })).not.toThrow();
    expect(settings().model).toBe("other");
    setItem.mockRestore();
  });

  it("セーブデータに、キーを入れない", async () => {
    const exportSaveData = vi.fn(async (_name: string) => "OPWS1.payload.signature");
    useGameStore.setState({
      engineWorker: { exportSaveData } as unknown as Remote<EngineWorker>,
    });
    await useGameStore.getState().saveGame(3);
    // エンジンへ渡すのはマップの名前だけで、保存するのはエンジンが返した文字列そのもの
    expect(JSON.stringify(exportSaveData.mock.calls)).not.toContain(KEY);
    expect(localStorage.getItem("openwars_save_slot_3")).toBe("OPWS1.payload.signature");
  });

  it("接続先、キー、モデルがそろうと使える。手元の LLM はキーがなくてもよい", () => {
    expect(isConfigured(settings())).toBe(true);
    expect(isConfigured({ ...settings(), apiKey: "" })).toBe(false);
    expect(isConfigured({ ...settings(), model: " " })).toBe(false);
    expect(isConfigured({ ...settings(), baseUrl: "http://x.example" })).toBe(false);
    expect(isConfigured({ ...settings(), baseUrl: "http://localhost:1234/v1", apiKey: "" })).toBe(
      true,
    );
  });
});
