import { afterEach, describe, expect, it, vi } from "vitest";
import {
  type ChatResult,
  type LlmError,
  listModels,
  streamChat,
  type ToolDefinition,
  testConnection,
} from "./client";

const KEY = "sk-secret-123";
const settings = {
  baseUrl: "https://llm.example/v1",
  apiKey: KEY,
  model: "test-model",
  toolSupport: true,
};
const messages = [{ role: "user" as const, content: "こんにちは" }];
const tool: ToolDefinition = {
  type: "function",
  function: { name: "look", description: "", parameters: { type: "object", properties: {} } },
};
const never = new AbortController().signal;

/** `text` を `size` バイトずつに切って流す応答 */
const streamOf = (text: string, size = 7, end: "close" | "error" = "close") => {
  const bytes = new TextEncoder().encode(text);
  let offset = 0;
  const body = new ReadableStream<Uint8Array>({
    pull(controller) {
      if (offset < bytes.length) {
        controller.enqueue(bytes.slice(offset, offset + size));
        offset += size;
      } else if (end === "close") controller.close();
      else controller.error(new TypeError("network error"));
    },
  });
  return new Response(body, { headers: { "Content-Type": "text/event-stream" } });
};
const event = (value: unknown) => `data: ${JSON.stringify(value)}\n\n`;
const delta = (content: object, finish: string | null = null) =>
  event({ choices: [{ index: 0, delta: content, finish_reason: finish }] });
const DONE = "data: [DONE]\n\n";

const fetchMock = vi.fn<typeof fetch>();
vi.stubGlobal("fetch", fetchMock);
afterEach(() => fetchMock.mockReset());

const chat = async (
  request = {},
): Promise<{ result?: ChatResult; error?: LlmError; shown: string }> => {
  let shown = "";
  try {
    const result = await streamChat(
      settings,
      { messages, ...request },
      (text) => {
        shown += text;
      },
      never,
    );
    return { result, shown };
  } catch (error) {
    return { error: error as LlmError, shown };
  }
};

describe("streamChat", () => {
  it("指定した接続先にだけ、2 つのヘッダーだけを付けて送る", async () => {
    fetchMock.mockResolvedValue(streamOf(delta({ content: "はい" }, "stop") + DONE));
    await chat({ tools: [tool], toolChoice: "auto" });

    expect(fetchMock).toHaveBeenCalledTimes(1);
    const [url, init] = fetchMock.mock.calls[0];
    expect(url).toBe("https://llm.example/v1/chat/completions");
    expect(init?.headers).toEqual({
      Authorization: `Bearer ${KEY}`,
      "Content-Type": "application/json",
    });
    expect(init).toMatchObject({
      method: "POST",
      redirect: "error",
      credentials: "omit",
      referrerPolicy: "no-referrer",
    });
    expect(JSON.parse(String(init?.body))).toEqual({
      model: "test-model",
      messages,
      stream: true,
      stream_options: { include_usage: true },
      tools: [tool],
      tool_choice: "auto",
    });
  });

  it("tool を渡さないときは、tool の項目を送らない", async () => {
    fetchMock.mockResolvedValue(streamOf(delta({ content: "はい" }, "stop") + DONE));
    await chat();
    const body = JSON.parse(String(fetchMock.mock.calls[0][1]?.body));
    expect(body).not.toHaveProperty("tools");
    expect(body).not.toHaveProperty("tool_choice");
  });

  it("キーがなければ、Authorization を送らない", async () => {
    fetchMock.mockResolvedValue(streamOf(delta({ content: "はい" }, "stop") + DONE));
    await streamChat({ ...settings, apiKey: "" }, { messages }, () => {}, never);
    expect(fetchMock.mock.calls[0][1]?.headers).toEqual({ "Content-Type": "application/json" });
  });

  it.each([1, 2, 5, 1000])("%i バイトずつ届いても、日本語が化けずにつながる", async (size) => {
    const stream = `${delta({ content: "戦闘ヘリで" })}${delta({ content: "装甲車を攻撃🚁" }, "stop")}${DONE}`;
    fetchMock.mockResolvedValue(streamOf(stream, size));
    const { result, shown } = await chat();
    expect(result?.text).toBe("戦闘ヘリで装甲車を攻撃🚁");
    expect(shown).toBe(result?.text);
  });

  it("改行が CRLF でも、コメントや空行、知らない項目が混ざっても読める", async () => {
    const stream =
      `: keep-alive\r\n\r\nevent: message\r\n${delta({ role: "assistant", content: null })}${delta(
        { content: "はい" },
        "stop",
      )}${DONE}`.replace(/(?<!\r)\n/g, "\r\n");
    fetchMock.mockResolvedValue(streamOf(stream, 3));
    expect((await chat()).result?.text).toBe("はい");
  });

  it("分かれて届いた 2 つの tool の呼び出しを、それぞれつなげる", async () => {
    const call = (index: number, part: object) => delta({ tool_calls: [{ index, ...part }] });
    const stream = [
      call(0, { id: "a", type: "function", function: { name: "look", arguments: "" } }),
      call(0, { function: { arguments: '{"x"' } }),
      call(1, { id: "b", type: "function", function: { name: "compare", arguments: '{"y":' } }),
      call(0, { function: { arguments: ":1}" } }),
      call(1, { function: { arguments: "2}" } }),
      delta({}, "tool_calls"),
      DONE,
    ].join("");
    fetchMock.mockResolvedValue(streamOf(stream));
    expect((await chat()).result?.toolCalls).toEqual([
      { id: "a", type: "function", function: { name: "look", arguments: '{"x":1}' } },
      { id: "b", type: "function", function: { name: "compare", arguments: '{"y":2}' } },
    ]);
  });

  it("tool の呼び出しに番号や ID がなくても受け取る", async () => {
    const stream =
      delta({ tool_calls: [{ function: { name: "look", arguments: "{}" } }] }, "tool_calls") + DONE;
    fetchMock.mockResolvedValue(streamOf(stream));
    const [first] = (await chat()).result?.toolCalls ?? [];
    expect(first.function).toEqual({ name: "look", arguments: "{}" });
    expect(first.id).not.toBe("");
  });

  it("ID を返さない接続先でも、答えをまたいで違う ID を付ける", async () => {
    const stream = delta(
      { tool_calls: [{ index: 0, id: "", function: { name: "look" } }] },
      "tool_calls",
    );
    fetchMock.mockImplementation(async () => streamOf(stream + DONE));
    const ids = [await chat(), await chat()].map(({ result }) => result?.toolCalls[0].id);
    expect(new Set(ids).size).toBe(2);
  });

  it("番号がすべて 0 でも、ID が違えば別の呼び出しとして分ける", async () => {
    const call = (part: object) => delta({ tool_calls: [{ index: 0, ...part }] });
    const stream = [
      call({ id: "a", function: { name: "look", arguments: '{"x":' } }),
      call({ function: { arguments: "1}" } }),
      call({ id: "b", function: { name: "compare", arguments: "{}" } }),
      delta({}, "tool_calls"),
      DONE,
    ].join("");
    fetchMock.mockResolvedValue(streamOf(stream));
    expect(
      (await chat()).result?.toolCalls.map(({ id, function: f }) => [id, f.name, f.arguments]),
    ).toEqual([
      ["a", "look", '{"x":1}'],
      ["b", "compare", "{}"],
    ]);
  });

  it("使用トークン数があれば返し、なければ null にする", async () => {
    const answer = delta({ content: "はい" }, "stop");
    fetchMock.mockResolvedValueOnce(
      streamOf(answer + event({ choices: [], usage: { total_tokens: 321 } }) + DONE),
    );
    expect((await chat()).result?.totalTokens).toBe(321);
    fetchMock.mockResolvedValueOnce(streamOf(answer + DONE));
    expect((await chat()).result?.totalTokens).toBeNull();
  });

  it("[DONE] がなくても、終わりの理由が届いていれば完了とする", async () => {
    fetchMock.mockResolvedValue(streamOf(delta({ content: "はい" }, "stop")));
    expect((await chat()).result?.text).toBe("はい");
  });

  it.each([
    ["何も言わずに閉じる", "close" as const],
    ["通信が切れる", "error" as const],
  ])("%sと interrupted になり、届いた分が残る", async (_, end) => {
    fetchMock.mockResolvedValue(streamOf(delta({ content: "途中まで" }), 7, end));
    const { error, shown } = await chat();
    expect(error?.kind).toBe("interrupted");
    expect(shown).toBe("途中まで");
  });

  it("ストリームの途中のエラーは server になる", async () => {
    const stream = delta({ content: "途中" }) + event({ error: { message: "overloaded" } });
    fetchMock.mockResolvedValue(streamOf(stream));
    const { error, shown } = await chat();
    expect(error?.kind).toBe("server");
    expect(shown).toBe("途中");
    expect(error?.message).toContain("overloaded");
  });

  it("ストリームに対応しない接続先の、まとめての答えも読める", async () => {
    fetchMock.mockResolvedValue(
      Response.json({
        choices: [{ message: { role: "assistant", content: "はい" }, finish_reason: "stop" }],
        usage: { total_tokens: 5 },
      }),
    );
    const { result, shown } = await chat();
    expect(result).toEqual({ text: "はい", toolCalls: [], totalTokens: 5 });
    expect(shown).toBe("はい");
  });

  it.each([
    [401, "auth"],
    [403, "auth"],
    [404, "not_found"],
    [400, "bad_request"],
    [422, "bad_request"],
    [402, "quota"],
    [429, "quota"],
    [500, "server"],
    [503, "server"],
  ])("状態 %i は %s と区別する", async (status, kind) => {
    fetchMock.mockResolvedValue(
      Response.json({ error: { message: `理由 ${KEY} です` } }, { status }),
    );
    const { error } = await chat();
    expect(error?.kind).toBe(kind);
    expect(error?.message).toContain("理由");
    expect(error?.message).not.toContain(KEY);
  });

  it("エラーの中身が JSON でなくても区別できる", async () => {
    fetchMock.mockResolvedValue(new Response("<html>Bad Gateway</html>", { status: 502 }));
    const { error } = await chat();
    expect(error?.kind).toBe("server");
    expect(error?.message).not.toContain("<html>");
  });

  it("LLM ではないページが返ったら、URL の誤りとする", async () => {
    fetchMock.mockResolvedValue(
      new Response("<html></html>", { headers: { "Content-Type": "text/html" } }),
    );
    expect((await chat()).error?.kind).toBe("not_found");
  });

  it("つながらないときは unreachable になる", async () => {
    fetchMock.mockRejectedValue(new TypeError("Failed to fetch"));
    const { error } = await chat();
    expect(error?.kind).toBe("unreachable");
    expect(error?.message).toContain("ブラウザからの接続を許可している接続先か");
  });

  it("プレイヤーが止めたら aborted になり、届いた分が残る", async () => {
    const controller = new AbortController();
    fetchMock.mockImplementation(async (_, init) => {
      const body = new ReadableStream<Uint8Array>({
        start(stream) {
          stream.enqueue(new TextEncoder().encode(delta({ content: "途中" })));
          init?.signal?.addEventListener("abort", () =>
            stream.error(new DOMException("止めた", "AbortError")),
          );
        },
      });
      return new Response(body, { headers: { "Content-Type": "text/event-stream" } });
    });
    const answer = streamChat(settings, { messages }, () => controller.abort(), controller.signal);
    await expect(answer).rejects.toMatchObject({ kind: "aborted" });
  });
});

describe("listModels", () => {
  it("モデルの名前を、順に並べて返す", async () => {
    fetchMock.mockResolvedValue(Response.json({ data: [{ id: "b" }, { id: "a" }, {}] }));
    expect(await listModels(settings, never)).toEqual(["a", "b"]);
    expect(fetchMock.mock.calls[0][0]).toBe("https://llm.example/v1/models");
    expect(fetchMock.mock.calls[0][1]?.headers).toEqual({ Authorization: `Bearer ${KEY}` });
  });

  it("一覧の形でなければ、エラーにする", async () => {
    fetchMock.mockResolvedValue(Response.json({ models: [] }));
    await expect(listModels(settings, never)).rejects.toMatchObject({ kind: "not_found" });
  });
});

describe("testConnection", () => {
  const plain = () => streamOf(delta({ content: "はい" }, "stop") + DONE);

  it("tool を呼べば、対応ありとする", async () => {
    const call = { index: 0, id: "a", function: { name: "ping", arguments: "{}" } };
    fetchMock.mockResolvedValue(streamOf(delta({ tool_calls: [call] }, "tool_calls") + DONE));
    expect(await testConnection(settings, never)).toEqual({ toolSupport: true });
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  it.each([400, 404, 422])(
    "tool を付けると %i で断られるモデルは、対応なしとする",
    async (status) => {
      fetchMock.mockResolvedValueOnce(Response.json({ error: {} }, { status }));
      fetchMock.mockResolvedValueOnce(plain());
      expect(await testConnection(settings, never)).toEqual({ toolSupport: false });
      expect(JSON.parse(String(fetchMock.mock.calls[1][1]?.body))).not.toHaveProperty("tools");
    },
  );

  it("tool を呼ばずに答えるモデルは、対応なしとする", async () => {
    fetchMock.mockImplementation(async () => plain());
    expect(await testConnection(settings, never)).toEqual({ toolSupport: false });
  });

  it("モデルや URL が誤っていれば、そのエラーを出す", async () => {
    fetchMock.mockImplementation(async () => Response.json({ error: {} }, { status: 404 }));
    await expect(testConnection(settings, never)).rejects.toMatchObject({ kind: "not_found" });
  });

  it("キーの誤りでは、2 度送らない", async () => {
    fetchMock.mockImplementation(async () => Response.json({ error: {} }, { status: 401 }));
    await expect(testConnection(settings, never)).rejects.toMatchObject({ kind: "auth" });
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });
});
