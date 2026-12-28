import { act, fireEvent, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useGameStore } from "../../../../store/gameStore";
import type { ChatRequest, ChatResult } from "../../llm/client";
import { useAdvisorStore } from "../../store/advisorStore";
import { useExecutionStore } from "../../store/executionStore";
import { useLlmSettings } from "../../store/llmSettingsStore";
import { smallMap } from "../../testing/fixtures";
import {
  type FakeEngine,
  FIRST_VERSION,
  resetAdvisor,
  settle,
  showScene,
} from "../../testing/game";
import { show } from "../../testing/render";

const streamChat = vi.hoisted(() => vi.fn());
vi.mock("../../llm/client", async (original) => ({
  ...(await original<typeof import("../../llm/client")>()),
  streamChat,
}));

import { LlmError } from "../../llm/client";
import { useChatStore } from "../../store/chatStore";
import { AdvisorSidebar } from "../AdvisorSidebar";

type OnText = (delta: string) => void;

const answerWith = (text: string, extra: Partial<ChatResult> = {}) =>
  streamChat.mockImplementation(async (_s: unknown, _r: ChatRequest, onText: OnText) => {
    onText(text);
    return { text, toolCalls: [], totalTokens: null, ...extra };
  });

describe("ChatPanel", () => {
  let engine: FakeEngine;
  const advisor = () => useAdvisorStore.getState();
  const input = () => screen.getByRole<HTMLTextAreaElement>("textbox", { name: "質問" });
  const log = () => screen.getByRole("log", { name: "会話" });
  const ask = async (text: string) => {
    fireEvent.change(input(), { target: { value: text } });
    fireEvent.click(screen.getByRole("button", { name: "送信" }));
    await act(settle);
  };
  const [unit] = smallMap.units;
  const [first] = smallMap.candidates;

  beforeEach(async () => {
    resetAdvisor();
    streamChat.mockReset();
    useChatStore.getState().clear();
    useLlmSettings
      .getState()
      .update({ baseUrl: "https://llm.example/v1", apiKey: "sk", model: "m", toolSupport: true });
    engine = showScene(smallMap);
    advisor().setOpen(true);
    await show(<AdvisorSidebar />);
  });
  afterEach(() => useChatStore.getState().clear());

  it("質問と返答を並べ、入力欄を空にする", async () => {
    answerWith("V4 の作戦です。");
    await ask("なぜこの手？");
    expect(log()).toHaveTextContent("なぜこの手？");
    expect(log()).toHaveTextContent("V4 の作戦です。");
    expect(input().value).toBe("");
  });

  it("返答の札に触れると、その部隊だけを示し、離すと返答全体に戻る", async () => {
    answerWith(
      `[[unit:${unit.id}]] と [[base:${smallMap.properties[0].x},${smallMap.properties[0].y}]]`,
    );
    await ask("？");
    expect(advisor().replyRefs).toHaveLength(2);
    const chip = within(log()).getByRole("button", { name: new RegExp(`${unit.x},${unit.y}`) });
    fireEvent.mouseEnter(chip);
    expect(advisor().touchedRef).toEqual({ kind: "unit", id: unit.id });
    fireEvent.mouseLeave(chip);
    expect(advisor().touchedRef).toBeNull();
    expect(advisor().replyRefs).toHaveLength(2);
  });

  it("返答が来ても、見ている欄を変えない", async () => {
    fireEvent.click(screen.getByRole("tab", { name: "戦略" }));
    answerWith(`[[unit:${unit.id}]] が危険です。`);
    await ask("？");
    expect(advisor().tab).toBe("strategy");
  });

  it("欄を切り替えても、閉じて開き直しても、会話が残る", async () => {
    answerWith("残る返答です。");
    await ask("？");
    for (const name of ["戦略", "おすすめ"]) {
      fireEvent.click(screen.getByRole("tab", { name }));
      await act(settle);
      expect(log()).toHaveTextContent("残る返答です。");
    }
    fireEvent.click(screen.getByRole("button", { name: "参謀本部を閉じる" }));
    act(() => advisor().setOpen(true));
    await act(settle);
    expect(log()).toHaveTextContent("残る返答です。");
  });

  it("書きかけの質問は、閉じて開き直しても残る", async () => {
    expect(input()).toHaveAttribute("placeholder", "参謀に相談する…");
    fireEvent.change(input(), { target: { value: "書きかけ" } });
    fireEvent.click(screen.getByRole("button", { name: "参謀本部を閉じる" }));
    act(() => advisor().setOpen(true));
    await act(settle);
    expect(input().value).toBe("書きかけ");
  });

  it("見立てを、V4 の戦略と別のかたまりで見せる", async () => {
    answerWith("V4 は都市を狙います。<opinion>守りが薄いです。</opinion>");
    await ask("？");
    const opinion = within(log()).getByRole("note", { name: /LLM の見立て/ });
    expect(opinion).toHaveTextContent("守りが薄いです。");
    expect(opinion).not.toHaveTextContent("都市を狙います");
  });

  it("返答の HTML は、文字として出す", async () => {
    answerWith('<img src=x onerror="alert(1)"><b>太字</b>');
    await ask("？");
    expect(log().querySelector("img, b")).toBeNull();
    expect(log()).toHaveTextContent('<img src=x onerror="alert(1)">');
  });

  it("選んでいる対象を入力欄の上に出し、外せる", async () => {
    act(() => advisor().pin({ kind: "unit", id: unit.id }));
    const context = screen.getByRole("group", { name: "質問の対象" });
    expect(context).toHaveTextContent(`(${unit.x},${unit.y})`);
    fireEvent.click(within(context).getByRole("button", { name: "対象を外す" }));
    expect(advisor().pinned).toBeNull();

    answerWith("はい");
    await ask("？");
    const [, request] = streamChat.mock.calls[0] as [unknown, ChatRequest];
    expect(JSON.stringify(request.messages)).not.toContain(`[[unit:${unit.id}]]`);
  });

  it("定型の選択肢を押すと、質問が送られる", async () => {
    answerWith("はい");
    fireEvent.click(screen.getByRole("button", { name: "なぜこの手？" }));
    await act(settle);
    expect(streamChat).toHaveBeenCalledTimes(1);
    expect(log()).toHaveTextContent("なぜこの手？");
  });

  it("返答の後は、LLM が出した選択肢を定型の代わりに出し、対象を変えると定型に戻す", async () => {
    const choices = [
      { kind: "question", label: "この先の危険は？" },
      { kind: "show", label: "戦略を見る", tab: "strategy" },
    ];
    answerWith("説明です。", {
      toolCalls: [
        {
          id: "a",
          type: "function",
          function: { name: "offer_choices", arguments: JSON.stringify({ choices }) },
        },
      ],
    });
    await ask("？");
    const options = () =>
      within(screen.getByRole("group", { name: "選択肢" }))
        .getAllByRole("button")
        .map((button) => button.textContent);
    expect(options()).toEqual(["この先の危険は？", "戦略を見る"]);

    act(() => advisor().pin({ kind: "unit", id: unit.id }));
    expect(options()).toContain("なぜ危ない？");
    expect(options()).not.toContain("この先の危険は？");
  });

  it("返答を待つ間は「止める」を出し、押すと届いた分を残して止まる", async () => {
    streamChat.mockImplementation(
      (_s: unknown, _r: ChatRequest, onText: OnText, signal: AbortSignal) =>
        new Promise((_, reject) => {
          onText("途中まで");
          signal.addEventListener("abort", () => reject(new LlmError("aborted")));
        }),
    );
    await ask("？");
    expect(screen.queryByRole("button", { name: "送信" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "止める" }));
    await act(settle);
    expect(log()).toHaveTextContent("途中まで");
    expect(log()).toHaveTextContent("止めました");
    expect(screen.getByRole("button", { name: "送信" })).toBeInTheDocument();
  });

  it("エラーを会話の中に出し、助言の欄は使える", async () => {
    streamChat.mockRejectedValue(new LlmError("auth"));
    await ask("？");
    expect(within(log()).getByRole("alert")).toHaveTextContent("API キーが正しくない");
    expect(screen.getByRole("table", { name: "候補" })).toBeInTheDocument();
  });

  it("返答の途中で盤面が変わったら、そのことを出す", async () => {
    streamChat.mockImplementation(async () => {
      useGameStore.setState({ unitData: [...smallMap.units] });
      return { text: "説明です。", toolCalls: [], totalTokens: null };
    });
    await ask("？");
    expect(log()).toHaveTextContent("盤面が変わりました");
  });

  it("使用トークンの累計を出す", async () => {
    answerWith("はい", { totalTokens: 1234 });
    expect(screen.queryByText(/トークン/)).toBeNull();
    await ask("？");
    await ask("？");
    expect(screen.getByText("2,468 トークン")).toBeInTheDocument();
  });

  it("Enter で送り、Shift+Enter と変換中の Enter では送らない", async () => {
    answerWith("はい");
    fireEvent.change(input(), { target: { value: "質問" } });
    fireEvent.keyDown(input(), { key: "Enter", shiftKey: true });
    fireEvent.keyDown(input(), { key: "Enter", isComposing: true });
    await act(settle);
    expect(streamChat).not.toHaveBeenCalled();
    fireEvent.keyDown(input(), { key: "Enter" });
    await act(settle);
    expect(streamChat).toHaveBeenCalledTimes(1);
  });

  it("変換を決める Enter を、変換中と伝えないブラウザ（Safari）でも送らない", async () => {
    answerWith("はい");
    expect(input()).toHaveAttribute("placeholder", "参謀に相談する…");
    fireEvent.change(input(), { target: { value: "書きかけ" } });
    fireEvent.keyDown(input(), { key: "Enter", keyCode: 229 });
    await act(settle);
    expect(streamChat).not.toHaveBeenCalled();
  });

  it("会話だけをたたんでも、ほかの欄は使え、開くと元に戻る", async () => {
    answerWith("返答です。");
    await ask("？");
    fireEvent.click(screen.getByRole("button", { name: "会話をたたむ" }));
    expect(screen.queryByRole("log")).toBeNull();
    expect(screen.getByRole("table", { name: "候補" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "会話を広げる" }));
    expect(log()).toHaveTextContent("返答です。");
  });

  it("境目を矢印キーで動かせ、低すぎも高すぎもしない", () => {
    const handle = screen.getByRole("separator", { name: "会話の高さ" });
    const height = () => advisor().chatHeight;
    const before = height();
    fireEvent.keyDown(handle, { key: "ArrowUp" });
    expect(height()).toBeGreaterThan(before);
    for (let i = 0; i < 100; i++) fireEvent.keyDown(handle, { key: "ArrowDown" });
    expect(height()).toBe(150);
    for (let i = 0; i < 100; i++) fireEvent.keyDown(handle, { key: "ArrowUp" });
    expect(height()).toBeLessThanOrEqual(window.innerHeight * 0.7);
  });

  it("未設定なら案内を出し、助言の欄はそのまま使える", async () => {
    act(() => useLlmSettings.getState().forgetKey());
    expect(screen.queryByRole("textbox", { name: "質問" })).toBeNull();
    expect(screen.getByRole("heading", { name: `おすすめ: ${first.label}` })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "LLM を設定する" }));
    expect(await screen.findByRole("dialog", { name: "LLM の設定" })).toBeInTheDocument();
  });

  it("敵の手番中と操作の途中は送れない", () => {
    fireEvent.change(input(), { target: { value: "質問" } });
    expect(screen.getByRole("button", { name: "送信" })).toBeEnabled();
    act(() => useGameStore.setState({ interactionState: "unit_selected" }));
    expect(screen.getByRole("button", { name: "送信" })).toBeDisabled();
    act(() =>
      useGameStore.setState({
        interactionState: "ai_thinking",
        turnInfo: { turn: 5, phase: "P2", funds: 0 },
      }),
    );
    expect(screen.getByRole("button", { name: "送信" })).toBeDisabled();
  });

  /** LLM が、質問に添えたおすすめの手の番号と、プレイヤーの案を比べて答える */
  const compareOwnMove = async () => {
    const moves = [{ move_id: first.move_id }, smallMap.candidates[1].move];
    streamChat
      .mockImplementationOnce(async () => ({
        text: "",
        toolCalls: [
          {
            id: "1",
            type: "function",
            function: { name: "compare_moves", arguments: JSON.stringify({ moves }) },
          },
        ],
        totalTokens: null,
      }))
      .mockImplementation(async () => ({ text: "比べました。", toolCalls: [], totalTokens: null }));
    await ask("軽歩兵で攻撃するのと比べて");
  };
  const ownMoveButton = () =>
    within(log()).getByRole("button", { name: `${smallMap.candidates[1].label}を実行する` });

  it("返答だけでは盤面を動かさず、比べた自分の手のボタンを押すと打つ", async () => {
    await compareOwnMove();
    expect(engine.advisorExecute).not.toHaveBeenCalled();
    fireEvent.click(ownMoveButton());
    await act(settle);
    expect(engine.advisorExecute.mock.calls).toEqual([
      [{ move: smallMap.candidates[1].move, board_version: FIRST_VERSION }],
    ]);
  });

  it("盤面が変わったら、前の返答で比べた手は実行できない", async () => {
    await compareOwnMove();
    expect(ownMoveButton()).toBeEnabled();
    expect(within(log()).getByRole("button", { name: `${first.label}を実行する` })).toBeEnabled();
    act(() => useGameStore.setState({ unitData: [...smallMap.units] }));
    await act(settle);
    expect(ownMoveButton()).toBeDisabled();
  });

  it("任せた手番が終わると総括の選択肢を出し、押されたときだけ LLM を呼ぶ", async () => {
    const summary = () => screen.queryByRole("button", { name: "この手番をまとめて" });
    expect(summary()).toBeNull();
    const move = {
      label: first.label,
      reason: "標的を減らします",
      unitType: "infantry",
      destroyed: { enemies: ["軽歩兵 (5,7)"], own: [] },
    };
    act(() => useExecutionStore.setState({ running: "delegation", log: [move] }));
    expect(summary()).toBeNull();
    act(() => useExecutionStore.setState({ running: null, outcome: "done" }));
    expect(summary()).toBeEnabled();
    expect(streamChat).not.toHaveBeenCalled();

    answerWith("まとめです。");
    fireEvent.click(summary() as HTMLElement);
    await act(settle);
    expect(streamChat).toHaveBeenCalledTimes(1);
    const [, { messages }] = streamChat.mock.calls[0];
    const question = messages[messages.length - 1].content;
    expect(question).toContain(`1. ${first.label}`);
    expect(question).toContain("標的を減らします");
    expect(question).toContain("敵の 軽歩兵 (5,7) を撃破");
    expect(log()).toHaveTextContent("まとめです。");
  });
});
