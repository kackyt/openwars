import { describe, expect, it } from "vitest";
import type { WireToolCall } from "./client";
import { buildWireMessages, type ChatTurn, OMITTED_RESULT } from "./conversation";

const call = (id: string, name = "get_strategy"): WireToolCall => ({
  id,
  type: "function",
  function: { name, arguments: "{}" },
});

const turn = (patch: Partial<ChatTurn>): ChatTurn => ({
  id: 1,
  revision: 5,
  question: "なぜ？",
  prompt: "[見ている欄: 戦略]\nなぜ？",
  contextLabel: "戦略の画面",
  steps: [],
  text: "",
  blocks: null,
  choices: [],
  comparison: null,
  moves: {},
  status: "done",
  error: null,
  boardChanged: false,
  ...patch,
});

const answered = turn({
  text: "答え",
  steps: [
    { kind: "assistant", text: "", toolCalls: [call("a"), call("b")] },
    { kind: "tool", callId: "a", name: "get_strategy", content: "戦略の結果", revision: 5 },
    { kind: "tool", callId: "b", name: "get_strategy", content: "もう 1 つ", revision: 5 },
    { kind: "assistant", text: "答え", toolCalls: [] },
  ],
});
const asking = turn({ id: 2, question: "次は？", prompt: "次は？", status: "streaming" });

const build = (turns: ChatTurn[], options = {}) =>
  buildWireMessages(turns, { revision: 5, toolSupport: true, snapshot: null, ...options });

/** すべての tool の呼び出しに、すぐ後の結果が 1 つずつある */
const expectPaired = (messages: ReturnType<typeof build>) => {
  messages.forEach((message, i) => {
    if (message.role !== "assistant" || !message.tool_calls) return;
    const ids = message.tool_calls.map(({ id }) => id);
    const results = messages.slice(i + 1, i + 1 + ids.length);
    expect(results.map((m) => (m.role === "tool" ? m.tool_call_id : null))).toEqual(ids);
  });
};

describe("buildWireMessages", () => {
  it("指示、これまでの会話、質問の順に並べる", () => {
    const messages = build([answered, asking]);
    expect(messages.map(({ role }) => role)).toEqual([
      "system",
      "user",
      "assistant",
      "tool",
      "tool",
      "assistant",
      "user",
    ]);
    expect(messages[1].content).toBe(answered.prompt);
    expect(messages[2]).toMatchObject({ content: null, tool_calls: [call("a"), call("b")] });
    expect(messages[3]).toEqual({ role: "tool", tool_call_id: "a", content: "戦略の結果" });
    expectPaired(messages);
  });

  it("古い盤面の tool の結果は、対を崩さずに省く", () => {
    const messages = build([answered, asking], { revision: 6 });
    const results = messages.filter(({ role }) => role === "tool");
    expect(results.map(({ content }) => content)).toEqual([OMITTED_RESULT, OMITTED_RESULT]);
    expectPaired(messages);
  });

  it("tool の途中で止めた返答も、呼び出しと結果の対をそろえる", () => {
    const stopped = turn({
      status: "stopped",
      steps: answered.steps.slice(0, 2),
      text: "",
    });
    const messages = build([stopped, asking]);
    expectPaired(messages);
    // 質問が 2 つ続かないように、返答がなかったことを挟む
    expect(messages[messages.length - 2].role).toBe("assistant");
  });

  it("途中で切れた返答は、届いた分を残す", () => {
    const cut = turn({ status: "error", text: "途中まで", steps: [] });
    const messages = build([cut, asking]);
    expect(messages[2]).toEqual({ role: "assistant", content: "途中まで" });
  });

  it("往復ごとに同じ ID を使い回す接続先でも、結果を取り違えない", () => {
    const reused = turn({
      text: "答え",
      steps: [
        { kind: "assistant", text: "", toolCalls: [call("x")] },
        { kind: "tool", callId: "x", name: "get_strategy", content: "1 回目", revision: 5 },
        { kind: "assistant", text: "", toolCalls: [call("x", "get_candidates")] },
        { kind: "tool", callId: "x", name: "get_candidates", content: "2 回目", revision: 5 },
        { kind: "assistant", text: "答え", toolCalls: [] },
      ],
    });
    const results = build([reused, asking]).filter(({ role }) => role === "tool");
    expect(results.map(({ content }) => content)).toEqual(["1 回目", "2 回目"]);
  });

  it.each(["", "{壊れた", "null"])("引数 %j は、接続先が読める空の引数にして送り返す", (args) => {
    const broken: WireToolCall = {
      id: "a",
      type: "function",
      function: { name: "get_strategy", arguments: args },
    };
    const asked = turn({
      text: "答え",
      steps: [
        { kind: "assistant", text: "", toolCalls: [broken] },
        { kind: "tool", callId: "a", name: "get_strategy", content: "結果", revision: 5 },
        { kind: "assistant", text: "答え", toolCalls: [] },
      ],
    });
    const [message] = build([asked, asking]).filter(({ role }) => role === "assistant");
    expect(message).toMatchObject({ tool_calls: [{ function: { arguments: "{}" } }] });
  });

  it("選択肢を出して終わった返答の本文を、2 度送らない", () => {
    const offered = turn({
      text: "説明です。",
      steps: [
        { kind: "assistant", text: "説明です。", toolCalls: [call("c", "offer_choices")] },
        { kind: "tool", callId: "c", name: "offer_choices", content: "表示しました", revision: 5 },
      ],
    });
    const messages = build([offered, asking]);
    expect(JSON.stringify(messages).split("説明です。")).toHaveLength(2);
    expectPaired(messages);
  });

  it("本文のない返答でも、空の発言を送らない", () => {
    const silent = turn({
      text: "答えを作れませんでした。",
      steps: [{ kind: "assistant", text: "", toolCalls: [] }],
    });
    const messages = build([silent, asking]);
    for (const message of messages) expect(message.content).not.toBe("");
    expect(messages[2]).toEqual({ role: "assistant", content: "答えを作れませんでした。" });
  });

  it("2 往復目の途中で切れたら、1 往復目に続けて届いた分だけを足す", () => {
    const cut = turn({
      status: "error",
      text: "調べます。\n\n途中まで",
      steps: [
        { kind: "assistant", text: "調べます。", toolCalls: [call("a")] },
        { kind: "tool", callId: "a", name: "get_strategy", content: "結果", revision: 5 },
      ],
    });
    const messages = build([cut, asking]);
    expect(messages[messages.length - 2]).toEqual({ role: "assistant", content: "途中まで" });
  });

  it("tool に対応しないモデルには、tool のやり取りを送らず、盤面を最後の質問にだけ添える", () => {
    const messages = build([answered, asking], { toolSupport: false, snapshot: "盤面の情報" });
    expect(messages.map(({ role }) => role)).toEqual(["system", "user", "assistant", "user"]);
    expect(messages[1].content).not.toContain("盤面の情報");
    expect(messages[2]).toEqual({ role: "assistant", content: "答え" });
    expect(messages[3].content).toContain("盤面の情報");
    expect(messages[3].content).toContain("次は？");
  });
});
