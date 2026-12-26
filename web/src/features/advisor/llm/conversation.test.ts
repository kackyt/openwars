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

  it("tool に対応しないモデルには、tool のやり取りを送らず、盤面を最後の質問にだけ添える", () => {
    const messages = build([answered, asking], { toolSupport: false, snapshot: "盤面の情報" });
    expect(messages.map(({ role }) => role)).toEqual(["system", "user", "assistant", "user"]);
    expect(messages[1].content).not.toContain("盤面の情報");
    expect(messages[2]).toEqual({ role: "assistant", content: "答え" });
    expect(messages[3].content).toContain("盤面の情報");
    expect(messages[3].content).toContain("次は？");
  });
});
