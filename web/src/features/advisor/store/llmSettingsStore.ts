/**
 * @file llmSettingsStore.ts
 * @description LLM の接続先、API キー、モデルの設定。
 * API キーは、このブラウザの localStorage にだけ保存します。
 * セーブデータ、コンソールのログ、Google Analytics には渡しません。
 */
import { create } from "zustand";

const STORAGE_KEY = "openwars_llm_settings";
const LOCAL_HOSTS = ["localhost", "127.0.0.1"];

export interface LlmSettings {
  baseUrl: string;
  apiKey: string;
  model: string;
  /** モデルが tool に対応しているか */
  toolSupport: boolean;
}

/** 接続先の入力補助 */
export const PRESETS = [
  { name: "OpenAI", baseUrl: "https://api.openai.com/v1" },
  { name: "OpenRouter", baseUrl: "https://openrouter.ai/api/v1" },
  { name: "Vercel AI Gateway", baseUrl: "https://ai-gateway.vercel.sh/v1" },
];

const INITIAL: LlmSettings = { baseUrl: "", apiKey: "", model: "", toolSupport: true };

const parseUrl = (input: string): URL | null => {
  try {
    return new URL(input);
  } catch {
    return null;
  }
};

const isLocal = (url: URL) => LOCAL_HOSTS.includes(url.hostname);

/** 入力された接続先を、使える形に直します。使えなければ理由を返します。 */
export const normalizeBaseUrl = (
  input: string,
): { ok: true; url: string } | { ok: false; reason: string } => {
  const url = parseUrl(input.trim());
  if (!url) return { ok: false, reason: "https:// から始まる URL を入れてください" };
  if (url.protocol !== "https:" && !(url.protocol === "http:" && isLocal(url))) {
    return { ok: false, reason: "接続先は https に限ります（localhost と 127.0.0.1 を除く）" };
  }
  if (url.username || url.password) {
    return { ok: false, reason: "URL にユーザー名やパスワードを含めないでください" };
  }
  if (url.search || url.hash) {
    return { ok: false, reason: "URL に ? や # を含めないでください" };
  }
  const path = url.pathname.replace(/\/+$/, "").replace(/\/chat\/completions$/, "");
  return { ok: true, url: url.origin + path };
};

/** キーを送ってよい相手が同じか。ホスト、ポート、http と https のどれかが違えば、別の相手とみなす */
export const sameOrigin = (a: string, b: string) =>
  a === b || (parseUrl(a)?.origin ?? a) === (parseUrl(b)?.origin ?? b);

/** 設定がそろっていて、LLM と話せるか。手元の LLM は、キーがなくてもよい */
export const isConfigured = ({ baseUrl, apiKey, model }: LlmSettings): boolean => {
  const normalized = normalizeBaseUrl(baseUrl);
  if (!normalized.ok || !model.trim()) return false;
  return apiKey !== "" || isLocal(new URL(normalized.url));
};

/** 保存した設定。なければ、または壊れていれば、最初の設定を返します。 */
export const loadSettings = (): LlmSettings => {
  try {
    const saved: unknown = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? "{}");
    const { baseUrl, apiKey, model, toolSupport } = (saved ?? {}) as Record<string, unknown>;
    const text = (value: unknown) => (typeof value === "string" ? value : "");
    return {
      baseUrl: text(baseUrl),
      apiKey: text(apiKey),
      model: text(model),
      toolSupport: toolSupport !== false,
    };
  } catch {
    return INITIAL;
  }
};

const save = ({ baseUrl, apiKey, model, toolSupport }: LlmSettings) => {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify({ baseUrl, apiKey, model, toolSupport }));
  } catch {
    // 保存できないブラウザでも、開いている間は入力した設定で使える
  }
};

interface LlmSettingsState extends LlmSettings {
  /** 設定を変えて保存する。接続先のホストが変わったら、前のホストのキーは消す */
  update: (patch: Partial<LlmSettings>) => void;
  forgetKey: () => void;
}

export const useLlmSettings = create<LlmSettingsState>((set, get) => ({
  ...loadSettings(),

  update: (patch) => {
    const current = get();
    const normalized = patch.baseUrl === undefined ? null : normalizeBaseUrl(patch.baseUrl);
    const next = normalized?.ok ? { ...patch, baseUrl: normalized.url } : patch;
    const moved = next.baseUrl !== undefined && !sameOrigin(current.baseUrl, next.baseUrl);
    set({ ...(moved ? { apiKey: "" } : {}), ...next });
    save(get());
  },

  forgetKey: () => {
    set({ apiKey: "" });
    save(get());
  },
}));
