/**
 * @file client.ts
 * @description OpenAI の Chat Completions 互換 API との通信。
 * 公式 SDK の独自ヘッダーは、CORS の事前確認で断る接続先があるので、fetch で直接呼びます。
 */
import type { LlmSettings } from "../store/llmSettingsStore";

export interface WireToolCall {
  id: string;
  type: "function";
  function: { name: string; arguments: string };
}

export type WireMessage =
  | { role: "system" | "user"; content: string }
  | { role: "assistant"; content: string | null; tool_calls?: WireToolCall[] }
  | { role: "tool"; tool_call_id: string; content: string };

export interface ToolDefinition {
  type: "function";
  function: { name: string; description: string; parameters: object };
}

export interface ChatRequest {
  messages: WireMessage[];
  tools?: ToolDefinition[];
  toolChoice?: "auto" | "none";
}

export interface ChatResult {
  text: string;
  toolCalls: WireToolCall[];
  /** 接続先が知らせた使用トークン数。知らせなければ null */
  totalTokens: number | null;
}

export type LlmErrorKind =
  | "auth"
  | "not_found"
  | "bad_request"
  | "quota"
  | "server"
  | "interrupted"
  | "unreachable"
  | "aborted";

const ERROR_TEXT: Record<LlmErrorKind, string> = {
  auth: "API キーが正しくないか、このモデルを使う権限がありません。",
  not_found: "接続先 URL かモデル名が正しくありません。",
  bad_request: "接続先が依頼を受け付けませんでした。モデルと tool 対応の設定を確かめてください。",
  quota: "利用上限に達したか、残高が足りません。",
  server: "接続先で障害が起きています。しばらくしてからもう一度試してください。",
  interrupted: "応答が途中で切れました。",
  // ブラウザは、CORS で断られたことと通信断を見分けられない
  unreachable:
    "接続できません。URL が正しいか、ブラウザからの接続を許可している接続先かを確かめてください。",
  aborted: "止めました。",
};

/** 接続先の説明を画面に出すときの、文字数の上限 */
const DETAIL_LIMIT = 300;

export class LlmError extends Error {
  readonly kind: LlmErrorKind;

  constructor(kind: LlmErrorKind, detail = "") {
    super(detail ? `${ERROR_TEXT[kind]}（${detail}）` : ERROR_TEXT[kind]);
    this.name = "LlmError";
    this.kind = kind;
  }
}

const kindOfStatus = (status: number): LlmErrorKind => {
  if (status === 401 || status === 403) return "auth";
  if (status === 404) return "not_found";
  if (status === 402 || status === 429) return "quota";
  return status >= 500 ? "server" : "bad_request";
};

/** 接続先が返したエラーの説明。キーが含まれていれば伏せます。 */
const detailOf = (body: unknown, apiKey: string): string => {
  const { error } = (body ?? {}) as { error?: { message?: unknown } | string };
  const message = typeof error === "string" ? error : error?.message;
  if (typeof message !== "string") return "";
  const masked = apiKey ? message.split(apiKey).join("***") : message;
  return masked.slice(0, DETAIL_LIMIT);
};

/** 接続先へ送ります。断られたら、種類を見分けて LlmError を投げます。 */
const send = async (
  { baseUrl, apiKey }: LlmSettings,
  path: string,
  init: RequestInit,
): Promise<Response> => {
  let response: Response;
  try {
    response = await fetch(`${baseUrl}${path}`, {
      ...init,
      headers: { ...(apiKey ? { Authorization: `Bearer ${apiKey}` } : {}), ...init.headers },
      // 別の接続先へ転送されて、キーや盤面の情報が渡らないようにする
      redirect: "error",
      credentials: "omit",
      referrerPolicy: "no-referrer",
    });
  } catch {
    throw new LlmError(init.signal?.aborted ? "aborted" : "unreachable");
  }
  if (response.ok) return response;
  const body: unknown = await response.json().catch(() => null);
  throw new LlmError(kindOfStatus(response.status), detailOf(body, apiKey));
};

interface WireDelta {
  content?: string | null;
  tool_calls?: {
    index?: number;
    id?: string;
    function?: { name?: string; arguments?: string };
  }[];
}

interface WireChunk {
  choices?: { delta?: WireDelta; message?: WireDelta; finish_reason?: string | null }[];
  usage?: { total_tokens?: number } | null;
  error?: unknown;
}

/** ID を返さない接続先のために補う ID の通し番号。答えをまたいで重ならないようにする */
let nextCallId = 1;

/** 届いた断片を、1 つの答えにまとめます。 */
class Answer {
  text = "";
  finished = false;
  private totalTokens: number | null = null;
  /** 呼び出しごとの断片。index は、接続先が付けた番号 */
  private readonly calls: { index: number; id: string; name: string; arguments: string }[] = [];

  constructor(private readonly onText: (delta: string) => void) {}

  add(chunk: WireChunk) {
    this.totalTokens = chunk.usage?.total_tokens ?? this.totalTokens;
    const choice = chunk.choices?.[0];
    if (!choice) return;
    if (choice.finish_reason) this.finished = true;
    const part = choice.delta ?? choice.message ?? {};
    if (part.content) {
      this.text += part.content;
      this.onText(part.content);
    }
    part.tool_calls?.forEach((call, position) => {
      const target = this.callOf(call.index ?? position, call.id ?? "");
      target.name += call.function?.name ?? "";
      target.arguments += call.function?.arguments ?? "";
    });
  }

  /** 断片の続きを足す呼び出し。番号がどれも同じ接続先があるので、違う ID が来たら別の呼び出しとする */
  private callOf(index: number, id: string) {
    const last = this.calls.filter((call) => call.index === index).pop();
    if (last && (!id || !last.id || last.id === id)) {
      last.id ||= id;
      return last;
    }
    const call = { index, id, name: "", arguments: "" };
    this.calls.push(call);
    return call;
  }

  result(): ChatResult {
    return {
      text: this.text,
      toolCalls: this.calls.map(({ id, name, arguments: args }) => ({
        id: id || `call_${nextCallId++}`,
        type: "function",
        function: { name, arguments: args },
      })),
      totalTokens: this.totalTokens,
    };
  }
}

/** Server-Sent Events の行を順に取り出します。文字や行の途中で切れて届いても、つなげてから渡します。 */
async function* linesOf(body: ReadableStream<Uint8Array>): AsyncGenerator<string> {
  const reader = body.getReader();
  const decoder = new TextDecoder();
  let rest = "";
  try {
    while (true) {
      const { done, value } = await reader.read();
      rest += done ? decoder.decode() : decoder.decode(value, { stream: true });
      const lines = rest.split("\n");
      // 最後の行は、まだ続きが届くかもしれない
      rest = done ? "" : (lines.pop() ?? "");
      for (const line of lines) yield line.replace(/\r$/, "");
      if (done) return;
    }
  } finally {
    // 途中でやめたときに、通信を残さない
    reader.cancel().catch(() => {});
  }
}

const readStream = async (
  body: ReadableStream<Uint8Array>,
  answer: Answer,
  { apiKey }: LlmSettings,
  signal: AbortSignal,
) => {
  try {
    for await (const line of linesOf(body)) {
      if (!line.startsWith("data:")) continue;
      const data = line.slice("data:".length).trim();
      if (data === "[DONE]") {
        answer.finished = true;
        break;
      }
      const chunk = parseChunk(data);
      if (!chunk) continue;
      if (chunk.error) throw new LlmError("server", detailOf(chunk, apiKey));
      answer.add(chunk);
    }
  } catch (error) {
    if (error instanceof LlmError) throw error;
    throw new LlmError(signal.aborted ? "aborted" : "interrupted");
  }
  if (signal.aborted) throw new LlmError("aborted");
  if (!answer.finished) throw new LlmError("interrupted");
};

const parseChunk = (data: string): WireChunk | null => {
  try {
    return JSON.parse(data) as WireChunk;
  } catch {
    // 1 つの断片が読めなくても、残りの返答は受け取る
    return null;
  }
};

/** 会話を送り、返答を受け取ります。本文は、届いた分から `onText` に渡します。 */
export const streamChat = async (
  settings: LlmSettings,
  { messages, tools, toolChoice }: ChatRequest,
  onText: (delta: string) => void,
  signal: AbortSignal,
): Promise<ChatResult> => {
  const response = await send(settings, "/chat/completions", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      model: settings.model,
      messages,
      stream: true,
      stream_options: { include_usage: true },
      ...(tools ? { tools, tool_choice: toolChoice ?? "auto" } : {}),
    }),
    signal,
  });

  const answer = new Answer(onText);
  const type = response.headers.get("Content-Type") ?? "text/event-stream";
  if (type.includes("application/json")) {
    const body = (await response.json().catch(() => null)) as WireChunk | null;
    if (body?.error) throw new LlmError("server", detailOf(body, settings.apiKey));
    if (!body?.choices) throw new LlmError("not_found");
    answer.add(body);
    return answer.result();
  }
  if (!type.includes("text/event-stream") || !response.body) throw new LlmError("not_found");
  await readStream(response.body, answer, settings, signal);
  return answer.result();
};

/** 接続先が使えるモデルの名前を、順に並べて返します。 */
export const listModels = async (settings: LlmSettings, signal: AbortSignal): Promise<string[]> => {
  const response = await send(settings, "/models", { method: "GET", signal });
  const body = (await response.json().catch(() => null)) as { data?: { id?: unknown }[] } | null;
  if (!Array.isArray(body?.data)) throw new LlmError("not_found");
  return body.data
    .map(({ id }) => id)
    .filter((id): id is string => typeof id === "string")
    .sort();
};

const PING: ToolDefinition = {
  type: "function",
  function: {
    name: "ping",
    description: "接続の確認に使う tool。引数はない",
    parameters: { type: "object", properties: {} },
  },
};

/** 通信、キー、モデルが使えることを確かめ、モデルが tool に対応しているかを調べます。 */
export const testConnection = async (
  settings: LlmSettings,
  signal: AbortSignal,
): Promise<{ toolSupport: boolean }> => {
  const messages: WireMessage[] = [
    { role: "user", content: "ping という tool を呼んでください。" },
  ];
  try {
    const { toolCalls } = await streamChat(settings, { messages, tools: [PING] }, () => {}, signal);
    return { toolSupport: toolCalls.length > 0 };
  } catch (error) {
    // tool に対応しないモデルは、tool を付けただけで断られる。誤った URL やモデル名と見分けるため、外して送り直す
    const maybeNoTools =
      error instanceof LlmError && ["bad_request", "not_found"].includes(error.kind);
    if (!maybeNoTools) throw error;
  }
  await streamChat(settings, { messages }, () => {}, signal);
  return { toolSupport: false };
};
