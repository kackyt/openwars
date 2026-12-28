/**
 * @file chatStore.ts
 * @description LLM との会話の状態。
 * LLM を呼ぶのは、プレイヤーが質問を送ったときと、質問か比較の選択肢を押したときだけです。
 */
import { create } from "zustand";
import { useGameStore } from "../../../store/gameStore";
import { acceptChoices, type Choice, defaultChoices } from "../llm/choices";
import { LlmError, streamChat, type WireToolCall } from "../llm/client";
import { questionContext } from "../llm/context";
import {
  buildWireMessages,
  type ChatTurn,
  type ConversationStep,
  type KnownMove,
} from "../llm/conversation";
import { parseReply, refsOf } from "../llm/reply";
import { boardSnapshot, type NamedMove, OFFER_CHOICES, runTool, TOOLS } from "../llm/tools";
import { canAsk, useAdvisorStore } from "./advisorStore";
import { isConfigured, useLlmSettings } from "./llmSettingsStore";

/** 1 回の返答で、tool の結果を渡して続きを求める回数の上限 */
const MAX_TOOL_ROUNDS = 6;
const NO_ANSWER = "答えを作れませんでした。もう一度尋ねてください。";

interface ChatState {
  turns: ChatTurn[];
  /** この対局で使ったトークンの累計。接続先が知らせた分だけ */
  totalTokens: number;
  /** 最後の返答が出した選択肢。盤面、欄、選んだ対象のどれかが変わると消す */
  offered: Choice[];
  /** 書きかけの質問 */
  draft: string;
  setDraft: (draft: string) => void;
  send: (question: string) => Promise<void>;
  choose: (choice: Choice) => Promise<void>;
  /** 返答を途中で止める。届いた分は残す */
  stop: () => void;
  /** 会話をすべて消す */
  clear: () => void;
}

const currentRevision = () => useAdvisorStore.getState().revision;

const withRevision = (
  moves: Record<string, NamedMove>,
  revision: number,
): Record<string, KnownMove> =>
  Object.fromEntries(Object.entries(moves).map(([id, move]) => [id, { ...move, revision }]));

/** 会話に出てきた手を、番号から引きます。番号は、その盤面でしか使えません。 */
export const findKnownMove = (turns: ChatTurn[], moveId: string): KnownMove | undefined =>
  turns.map(({ moves }) => moves[moveId]).find(Boolean);

const joinText = (before: string, after: string) =>
  before && after ? `${before}\n\n${after}` : before + after;

const parseArguments = (text: string): unknown => {
  try {
    return JSON.parse(text);
  } catch {
    return null;
  }
};

export const useChatStore = create<ChatState>((set, get) => {
  let request: AbortController | null = null;
  let nextId = 1;

  const turnOf = (id: number) => get().turns.find((turn) => turn.id === id);
  /** 会話 `id` を書き換えます。消した会話なら、何もしません。 */
  const patch = (id: number, change: (turn: ChatTurn) => Partial<ChatTurn>) =>
    set((state) => ({
      turns: state.turns.map((turn) => (turn.id === id ? { ...turn, ...change(turn) } : turn)),
    }));
  const addStep = (id: number, step: ConversationStep) =>
    patch(id, ({ steps }) => ({ steps: [...steps, step] }));

  /** LLM が呼んだ tool を 1 つ実行し、結果を記録します。 */
  const callTool = async (id: number, { id: callId, function: call }: WireToolCall) => {
    const revision = currentRevision();
    if (call.name === OFFER_CHOICES) {
      addStep(id, {
        kind: "tool",
        callId,
        name: call.name,
        content: "選択肢を表示しました",
        revision,
      });
      return;
    }
    const { content, moves, comparison } = await runTool(call.name, call.arguments);
    addStep(id, { kind: "tool", callId, name: call.name, content, revision });
    patch(id, (turn) => ({
      moves: { ...turn.moves, ...withRevision(moves, revision) },
      comparison: comparison ?? turn.comparison,
    }));
  };

  /** 答えがそろうまで、tool の往復を続けます。 */
  const converse = async (id: number, snapshot: string | null, signal: AbortSignal) => {
    const settings = useLlmSettings.getState();
    const { toolSupport } = settings;
    for (let round = 0; round <= MAX_TOOL_ROUNDS; round++) {
      const isLastRound = round === MAX_TOOL_ROUNDS;
      const textBefore = turnOf(id)?.text ?? "";
      let received = "";
      const result = await streamChat(
        settings,
        {
          messages: buildWireMessages(get().turns, {
            revision: currentRevision(),
            toolSupport,
            snapshot,
          }),
          // tool を使い切った後も定義は送る。履歴に呼び出しが残るので、ないと断る接続先がある
          ...(toolSupport ? { tools: TOOLS, toolChoice: isLastRound ? "none" : "auto" } : {}),
        },
        (delta) => {
          received += delta;
          patch(id, () => ({ text: joinText(textBefore, received) }));
        },
        signal,
      );
      if (!turnOf(id)) return;
      set(({ totalTokens }) => ({ totalTokens: totalTokens + (result.totalTokens ?? 0) }));

      const toolCalls = isLastRound ? [] : result.toolCalls;
      patch(id, () => ({ text: joinText(textBefore, result.text) }));
      addStep(id, { kind: "assistant", text: result.text, toolCalls });
      for (const call of toolCalls) {
        await callTool(id, call);
        if (signal.aborted) throw new LlmError("aborted");
      }
      const answered = (turnOf(id)?.text ?? "").trim() !== "";
      const onlyChoices = toolCalls.every(({ function: { name } }) => name === OFFER_CHOICES);
      // 本文があって、残りが選択肢の表示だけなら、もう一度呼んで料金をかけない
      if (toolCalls.length === 0 || (onlyChoices && answered)) return;
    }
  };

  /** 終わった返答を、今の盤面で文と札に分けて残します。 */
  const freeze = (id: number) => {
    const { unitData: units, propertyData: properties } = useGameStore.getState();
    patch(id, ({ text, moves }) => ({
      blocks: parseReply(text, { units, properties, moves }, false),
    }));
  };

  /** 返答が終わったときの、選択肢と本文の仕上げ */
  const finish = (id: number) => {
    patch(id, (turn) => {
      const { tab, pinned } = useAdvisorStore.getState();
      const offered = turn.steps
        .flatMap((step) => (step.kind === "assistant" ? step.toolCalls : []))
        .filter(({ function: { name } }) => name === OFFER_CHOICES)
        .pop();
      return {
        status: "done",
        text: turn.text.trim() ? turn.text : NO_ANSWER,
        choices: acceptChoices(
          offered ? parseArguments(offered.function.arguments) : null,
          // 手の番号は、その盤面でしか使えない
          new Set(
            Object.keys(turn.moves).filter((id) => turn.moves[id].revision === currentRevision()),
          ),
          defaultChoices(tab, pinned),
        ),
      };
    });
    freeze(id);
    const turn = turnOf(id);
    if (!turn) return;
    // 触れた場所を、見ている欄の表示に重ねる。欄は切り替えない
    useAdvisorStore.getState().showRefs(refsOf(turn.blocks ?? []));
    set({ offered: turn.choices });
  };

  /** `question` を画面に出し、`body` に見ている画面の説明を添えて LLM へ送ります。 */
  const submit = async (question: string, body: string) => {
    const settings = useLlmSettings.getState();
    if (!question.trim() || request || !isConfigured(settings)) return;
    if (!canAsk(useGameStore.getState())) return;

    const controller = new AbortController();
    request = controller;
    const id = nextId++;
    const revision = currentRevision();
    const context = questionContext();
    // 同じ盤面の手は、前の返答で調べたものも番号で呼べる。LLM は履歴の番号をそのまま使う
    const knownMoves = Object.fromEntries(
      get().turns.flatMap(({ moves }) =>
        Object.entries(moves).filter(([, move]) => move.revision === revision),
      ),
    );
    const turn: ChatTurn = {
      id,
      revision,
      question: question.trim(),
      prompt: `${context.text}\n${body.trim()}`,
      contextLabel: context.label,
      steps: [],
      text: "",
      blocks: null,
      choices: [],
      comparison: null,
      moves: knownMoves,
      status: "streaming",
      error: null,
      boardChanged: false,
    };
    set(({ turns }) => ({ turns: [...turns, turn], offered: [] }));
    useAdvisorStore.getState().showRefs([]);

    try {
      const board = settings.toolSupport ? null : await boardSnapshot();
      if (board) {
        patch(id, ({ moves }) => ({
          moves: { ...moves, ...withRevision(board.moves, revision) },
        }));
      }
      await converse(id, board?.content ?? null, controller.signal);
      finish(id);
    } catch (error) {
      const stopped = controller.signal.aborted;
      patch(id, () => ({
        status: stopped ? "stopped" : "error",
        error: stopped ? null : error instanceof Error ? error.message : String(error),
      }));
      freeze(id);
    } finally {
      if (request === controller) request = null;
    }
  };

  return {
    turns: [],
    totalTokens: 0,
    offered: [],
    draft: "",

    setDraft: (draft) => set({ draft }),

    send: (question) => submit(question, question),

    choose: async (choice) => {
      const known = (moveId: string): KnownMove | undefined => {
        const move = findKnownMove(get().turns, moveId);
        // 手の番号は、その盤面でしか使えない
        return move?.revision === currentRevision() ? move : undefined;
      };
      if (choice.kind === "question") {
        await submit(choice.label, choice.prompt);
        return;
      }
      if (choice.kind === "compare") {
        if (!choice.moveIds.every(known)) return;
        const moves = choice.moveIds.map((id) => `[[move:${id}]]`).join(" と ");
        await submit(choice.label, `${choice.label}: ${moves} を比べてください。`);
        return;
      }
      const move = choice.moveId ? known(choice.moveId) : null;
      if (choice.moveId && !move) return;
      const { setTab, pin } = useAdvisorStore.getState();
      setTab(choice.tab);
      if (move) pin({ kind: "move", move: move.move });
    },

    stop: () => request?.abort(),

    clear: () => {
      request?.abort();
      request = null;
      set({ turns: [], totalTokens: 0, offered: [], draft: "" });
      useAdvisorStore.getState().showRefs([]);
    },
  };
});

/** 盤面と対局を見張ります。戻り値は、見張りをやめる関数です。 */
export const startChatSync = (): (() => void) => {
  // 返答の途中で盤面が変わったら、その返答に印を付ける
  const stopBoard = useAdvisorStore.subscribe(({ revision, tab, pinned }, previous) => {
    if (revision === previous.revision && tab === previous.tab && pinned === previous.pinned) {
      return;
    }
    if (useChatStore.getState().offered.length > 0) useChatStore.setState({ offered: [] });
    if (revision === previous.revision) return;
    if (!useChatStore.getState().turns.some(({ status }) => status === "streaming")) return;
    useChatStore.setState(({ turns }) => ({
      turns: turns.map((turn) =>
        turn.status === "streaming" ? { ...turn, boardChanged: true } : turn,
      ),
    }));
  });
  // 会話は対局中だけ持つ。ロードと新しい対局で消す
  const stopGame = useGameStore.subscribe(({ gameEpoch }, previous) => {
    if (gameEpoch !== previous.gameEpoch) useChatStore.getState().clear();
  });
  return () => {
    stopBoard();
    stopGame();
  };
};
