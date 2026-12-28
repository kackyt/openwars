import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useGameStore } from "../../../store/gameStore";
import type { ChatRequest, ChatResult, WireToolCall } from "../llm/client";
import { smallMap, threatenedBy } from "../testing/fixtures";
import { type FakeEngine, resetAdvisor, settle, showScene } from "../testing/game";

const streamChat = vi.hoisted(() => vi.fn());
vi.mock("../llm/client", async (original) => ({
  ...(await original<typeof import("../llm/client")>()),
  streamChat,
}));

import { LlmError } from "../llm/client";
import { refsOf } from "../llm/reply";
import { strategyForLlm } from "../llm/view";
import { startAdvisorSync, useAdvisorStore } from "./advisorStore";
import { startChatSync, useChatStore } from "./chatStore";
import { useLlmSettings } from "./llmSettingsStore";

type Stream = (
  request: ChatRequest,
  onText: (delta: string) => void,
  signal: AbortSignal,
) => Promise<ChatResult>;

/** 送られるたびに、次の答えを順に返す LLM の代わり */
const answerWith = (...answers: (Partial<ChatResult> | Stream)[]) => {
  streamChat.mockImplementation(async (_settings, request, onText, signal) => {
    const answer = answers.length > 1 ? answers.shift() : answers[0];
    if (typeof answer === "function") return answer(request, onText, signal);
    if (answer?.text) onText(answer.text);
    return { text: "", toolCalls: [], totalTokens: null, ...answer };
  });
};
const call = (name: string, args: unknown = {}, id = name): WireToolCall => ({
  id,
  type: "function",
  function: { name, arguments: typeof args === "string" ? args : JSON.stringify(args) },
});
const requests = (): ChatRequest[] => streamChat.mock.calls.map(([, request]) => request);
/** 止められるまで返らない答え */
const hang: Stream = (_, onText, signal) =>
  new Promise((_resolve, reject) => {
    onText("途中");
    signal.addEventListener("abort", () => reject(new LlmError("aborted")));
  });

describe("chatStore", () => {
  let engine: FakeEngine;
  let stops: (() => void)[];
  const chat = () => useChatStore.getState();
  const last = () => chat().turns[chat().turns.length - 1];
  const changeBoard = () => useGameStore.setState({ unitData: [...smallMap.units] });

  beforeEach(async () => {
    resetAdvisor();
    streamChat.mockReset();
    useLlmSettings.getState().update({
      baseUrl: "https://llm.example/v1",
      apiKey: "sk-test",
      model: "m",
      toolSupport: true,
    });
    chat().clear();
    engine = showScene(smallMap);
    stops = [startAdvisorSync(), startChatSync()];
    useAdvisorStore.getState().setOpen(true);
    await settle();
  });
  afterEach(() => {
    chat().clear();
    for (const stop of stops) stop();
  });

  it("質問に、見ている欄と、表示している手を添える", async () => {
    answerWith({ text: "V4 の作戦です。", totalTokens: 100 });
    await chat().send("なぜこの手？");

    const [{ messages, tools }] = requests();
    const question = messages[messages.length - 1].content;
    expect(question).toContain("見ている欄: おすすめ");
    expect(question).toContain(`[[move:${smallMap.candidates[0].move_id}]]`);
    expect(question).toContain("なぜこの手？");
    expect(tools).toHaveLength(6);
    expect(last()).toMatchObject({
      question: "なぜこの手？",
      text: "V4 の作戦です。",
      status: "done",
      boardChanged: false,
    });
    expect(chat().totalTokens).toBe(100);
  });

  it("選んでいる拠点や部隊を、ID を付けて添える", async () => {
    answerWith({ text: "はい" });
    const [unit] = smallMap.units;
    useAdvisorStore.getState().setTab("strategy");
    useAdvisorStore.getState().pin({ kind: "unit", id: unit.id });
    await chat().send("なぜ危ない？");
    expect(last().contextLabel).toContain(`(${unit.x},${unit.y})`);
    expect(last().prompt).toContain(`[[unit:${unit.id}]]`);
  });

  it("tool の結果を渡して、続きを答えさせる", async () => {
    answerWith(
      { toolCalls: [call("get_strategy")], totalTokens: 10 },
      { text: "都市を狙います。", totalTokens: 20 },
    );
    await chat().send("次に狙う拠点は？");

    expect(engine.advisorStrategy).toHaveBeenCalledTimes(1);
    const { messages } = requests()[1];
    expect(messages[messages.length - 1]).toEqual({
      role: "tool",
      tool_call_id: "get_strategy",
      content: JSON.stringify(strategyForLlm(smallMap.strategy)),
    });
    expect(last().text).toBe("都市を狙います。");
    expect(chat().totalTokens).toBe(30);
  });

  it("6 往復したら、tool を使わせずに答えさせる", async () => {
    let id = 0;
    answerWith(async (request) =>
      request.toolChoice === "none"
        ? { text: "手元の情報で答えます。", toolCalls: [], totalTokens: null }
        : { text: "", toolCalls: [call("get_strategy", {}, `c${id++}`)], totalTokens: null },
    );
    await chat().send("？");
    expect(requests()).toHaveLength(7);
    expect(requests().map(({ toolChoice }) => toolChoice)).toEqual([
      ...Array(6).fill("auto"),
      "none",
    ]);
    expect(last()).toMatchObject({ status: "done", text: "手元の情報で答えます。" });
  });

  it("最後まで tool を呼び続けるモデルでも終わる", async () => {
    answerWith({ toolCalls: [call("get_strategy")] });
    await chat().send("？");
    expect(requests()).toHaveLength(7);
    expect(last().status).toBe("done");
    expect(last().text).not.toBe("");
  });

  it("本文と選択肢だけの返答なら、もう一度呼ばない", async () => {
    const choices = [
      { kind: "question", label: "危険は？", prompt: "危険は？" },
      { kind: "show", label: "戦略を見る", tab: "strategy" },
    ];
    answerWith({ text: "説明です。", toolCalls: [call("offer_choices", { choices })] });
    await chat().send("？");
    expect(requests()).toHaveLength(1);
    expect(last().choices.map(({ label }) => label)).toEqual(["危険は？", "戦略を見る"]);
  });

  it("本文がないまま選択肢だけ出したら、説明を求める", async () => {
    answerWith({ toolCalls: [call("offer_choices", { choices: [] })] }, { text: "説明です。" });
    await chat().send("？");
    expect(requests()).toHaveLength(2);
    expect(last().text).toBe("説明です。");
  });

  it("比べた手の表と、手の番号を返答に残す", async () => {
    const [first] = smallMap.candidates;
    answerWith(
      { toolCalls: [call("get_candidates")] },
      {
        toolCalls: [call("compare_moves", { moves: [{ move_id: first.move_id }] })],
      },
      { text: "比べました。" },
    );
    await chat().send("比べて");
    expect(last().comparison).toEqual(smallMap.comparison.slice(0, 1));
    expect(last().moves[first.move_id]).toMatchObject({ move: first.move, label: first.label });
  });

  it("途中で End Turn を押すと、tool を断り、盤面が変わったと分かる", async () => {
    answerWith(
      async () => {
        useGameStore.setState({ turnInfo: { turn: 5, phase: "P2", funds: 0 } });
        return { text: "", toolCalls: [call("get_candidates")], totalTokens: null };
      },
      { text: "敵の手番です。" },
    );
    const before = engine.advisorCandidates.mock.calls.length;
    await chat().send("？");
    expect(engine.advisorCandidates).toHaveBeenCalledTimes(before);
    expect(JSON.stringify(requests()[1].messages)).toContain("enemy_turn");
    expect(last()).toMatchObject({ status: "done", boardChanged: true });
  });

  it("拠点について聞くときは、どの一覧の拠点かを添える", async () => {
    answerWith({ text: "はい" });
    const target = threatenedBy(smallMap, 3);
    engine.advisorStrategy.mockResolvedValue({
      strategy: { ...smallMap.strategy, defenses: { status: "planned", value: [target] } },
    });
    useAdvisorStore.getState().setTab("strategy");
    await settle();
    useAdvisorStore.getState().pin({ kind: "defense", at: target.at });
    await chat().send("ここは？");
    expect(last().prompt).toContain("守りたい拠点");
  });

  it("盤面を集めている途中で End Turn を押したら、残りを敵の盤面から取らない", async () => {
    useLlmSettings.getState().update({ toolSupport: false });
    answerWith({ text: "はい" });
    engine.advisorStrategy.mockClear();
    engine.advisorAnalyze.mockClear();
    engine.advisorCandidates.mockImplementationOnce(async () => {
      useGameStore.setState({ endingTurn: true });
      return { candidates: smallMap.candidates };
    });
    await chat().send("？");
    expect(engine.advisorAnalyze).not.toHaveBeenCalled();
    expect(engine.advisorStrategy).not.toHaveBeenCalled();
    const { messages } = requests()[0];
    expect(messages[messages.length - 1].content).not.toContain("unit_threats");
  });

  it("部隊が動いたり倒されたりしても、前の返答の文は変わらない", async () => {
    const [unit, ...rest] = smallMap.units;
    answerWith({ text: `[[unit:${unit.id}]] が危険です。` });
    await chat().send("？");
    const before = last().blocks;
    expect(JSON.stringify(before)).toContain(`(${unit.x},${unit.y})`);
    useGameStore.setState({ unitData: rest });
    expect(last().blocks).toEqual(before);
  });

  it("LLM が比べた自分の案は、別の欄からでも選んで見られる", async () => {
    const move = { kind: "wait", unit: smallMap.units[0].id, to: { x: 0, y: 0 } } as const;
    engine.advisorCompare.mockResolvedValue({
      moves: [{ ...smallMap.comparison[0], move_id: "9:9", label: "自分の案" }],
    });
    answerWith({ toolCalls: [call("compare_moves", { moves: [move] })] }, { text: "比べました。" });
    useAdvisorStore.getState().setTab("strategy");
    changeBoard();
    await settle();
    await chat().send("？");
    await chat().choose({ kind: "show", label: "見る", tab: "recommend", moveId: "9:9" });
    await settle();
    expect(useAdvisorStore.getState().candidates.status).toBe("ready");
    expect(useAdvisorStore.getState().pinned).toEqual({ kind: "move", move });
  });

  it("途中で自分の手を打つと、盤面が変わったと分かる", async () => {
    answerWith(async () => {
      changeBoard();
      return { text: "説明です。", toolCalls: [], totalTokens: null };
    });
    await chat().send("？");
    expect(last().boardChanged).toBe(true);
  });

  it("途中で盤面が変わったら、前の盤面の手を使う選択肢は出さない", async () => {
    const [first, second] = smallMap.candidates;
    const choices = [
      { kind: "compare", label: "2 つを比べる", move_ids: [first.move_id, second.move_id] },
    ];
    answerWith({ toolCalls: [call("get_candidates")] }, async (_, onText) => {
      onText("説明です。");
      changeBoard();
      return {
        text: "説明です。",
        toolCalls: [call("offer_choices", { choices })],
        totalTokens: null,
      };
    });
    await chat().send("？");
    expect(last().text).toBe("説明です。");
    expect(chat().offered.map(({ label }) => label)).not.toContain("2 つを比べる");
  });

  it("途中でロードすると、通信を止めて会話を消し、前の返答を混ぜない", async () => {
    let signal: AbortSignal | undefined;
    answerWith((request, onText, given) => {
      signal = given;
      return hang(request, onText, given);
    });
    const sent = chat().send("？");
    await settle();
    expect(last().text).toBe("途中");

    useGameStore.setState((state) => ({ gameEpoch: state.gameEpoch + 1 }));
    await sent;
    expect(signal?.aborted).toBe(true);
    expect(chat().turns).toEqual([]);
    expect(chat().totalTokens).toBe(0);

    answerWith({ text: "新しい対局です。" });
    await settle();
    await chat().send("？");
    expect(chat().turns).toHaveLength(1);
    expect(requests()[1].messages).toHaveLength(2);
  });

  it("止めると、届いた分を残して終わり、続けて質問できる", async () => {
    answerWith(hang, { text: "はい" });
    const sent = chat().send("1 つ目");
    await settle();
    chat().stop();
    await sent;
    expect(last()).toMatchObject({ status: "stopped", text: "途中" });
    await chat().send("2 つ目");
    expect(last()).toMatchObject({ status: "done", text: "はい" });
  });

  it("エラーの理由と、届いた分を残し、助言は使い続けられる", async () => {
    answerWith(async (_, onText) => {
      onText("途中まで");
      throw new LlmError("quota");
    });
    await chat().send("？");
    expect(last()).toMatchObject({ status: "error", text: "途中まで" });
    expect(last().error).toContain("利用上限");
    expect(useAdvisorStore.getState().candidates.status).toBe("ready");
  });

  it("返答を待つ間の 2 つ目の質問は送らない", async () => {
    answerWith(hang);
    const sent = chat().send("1 つ目");
    await settle();
    await chat().send("2 つ目");
    expect(chat().turns).toHaveLength(1);
    chat().stop();
    await sent;
  });

  it.each([
    ["空の質問", () => "  "],
    [
      "未設定",
      () => {
        useLlmSettings.getState().forgetKey();
        return "？";
      },
    ],
    [
      "敵の手番中",
      () => {
        useGameStore.setState({ turnInfo: { turn: 5, phase: "P2", funds: 0 } });
        return "？";
      },
    ],
    [
      "部隊を操作している途中",
      () => {
        useGameStore.setState({ interactionState: "unit_selected" });
        return "？";
      },
    ],
  ])("%sでは送らない", async (_, prepare) => {
    answerWith({ text: "はい" });
    await chat().send(prepare());
    expect(streamChat).not.toHaveBeenCalled();
    expect(chat().turns).toEqual([]);
  });

  it("欄の切り替え、対象の選択、手番の進行、表示の選択肢では、LLM を呼ばない", async () => {
    answerWith({ text: "はい" });
    const advisor = useAdvisorStore.getState();
    advisor.setTab("strategy");
    advisor.pin({ kind: "unit", id: smallMap.units[0].id });
    changeBoard();
    await settle();
    advisor.setTab("recommend");
    await chat().choose({ kind: "show", label: "戦略を見る", tab: "strategy", moveId: null });
    await settle();
    expect(useAdvisorStore.getState().tab).toBe("strategy");
    expect(streamChat).not.toHaveBeenCalled();
  });

  it("手を示す選択肢は、その候補を選んで見せる", async () => {
    const [, second] = smallMap.candidates;
    answerWith({ toolCalls: [call("get_candidates")] }, { text: "候補です。" });
    await chat().send("？");
    useAdvisorStore.getState().setTab("strategy");
    await chat().choose({
      kind: "show",
      label: "候補 2",
      tab: "recommend",
      moveId: second.move_id,
    });
    expect(useAdvisorStore.getState()).toMatchObject({
      tab: "recommend",
      pinned: { kind: "move", move: second.move },
    });
  });

  it("比べる選択肢は、手の番号を付けて質問する。盤面が変わっていれば送らない", async () => {
    const [first, second] = smallMap.candidates;
    const compare = {
      kind: "compare",
      label: "2 つを比べる",
      moveIds: [first.move_id, second.move_id],
    } as const;
    answerWith({ toolCalls: [call("get_candidates")] }, { text: "はい" });
    await chat().send("？");
    await chat().choose(compare);
    expect(last().question).toBe("2 つを比べる");
    expect(last().prompt).toContain(`[[move:${second.move_id}]]`);

    const count = chat().turns.length;
    changeBoard();
    await settle();
    await chat().choose(compare);
    expect(chat().turns).toHaveLength(count);
  });

  it("同じ盤面なら、前の返答で調べた手を、次の返答でも札と選択肢に使える", async () => {
    const [first, second] = smallMap.candidates;
    answerWith({ toolCalls: [call("get_candidates")] }, { text: "候補です。" });
    await chat().send("？");
    const text = `[[move:${first.move_id}]] です。`;
    const compare = { kind: "compare", label: "比べる", move_ids: [first.move_id, second.move_id] };
    const offer = call("offer_choices", {
      choices: [compare, { kind: "question", label: "次は？", prompt: "次は？" }],
    });
    answerWith({ text, toolCalls: [offer] });
    await chat().send("もう一度");
    expect(refsOf(last().blocks ?? [])).toEqual([{ kind: "move", id: first.move_id }]);
    expect(last().choices).toContainEqual(expect.objectContaining({ kind: "compare" }));

    // 盤面が変わったら、前の番号は使わせない
    changeBoard();
    await settle();
    await chat().send("もう一度");
    expect(refsOf(last().blocks ?? [])).toEqual([]);
  });

  it("tool に対応しないモデルには、盤面の情報を添えて、tool を送らない", async () => {
    useLlmSettings.getState().update({ toolSupport: false });
    answerWith({ text: `[[move:${smallMap.candidates[0].move_id}]] です。` });
    await chat().send("なぜこの手？");
    const [{ messages, tools }] = requests();
    expect(tools).toBeUndefined();
    const question = messages[messages.length - 1].content ?? "";
    expect(question).toContain("unit_threats");
    expect(question).toContain("captures");
    expect(question).toContain(smallMap.candidates[0].move_id);
    expect(question).not.toContain("threat_cells");
    expect(last().moves[smallMap.candidates[0].move_id]).toBeDefined();
    expect(last().choices.length).toBeGreaterThanOrEqual(2);
  });
});
