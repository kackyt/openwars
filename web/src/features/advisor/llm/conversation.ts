/**
 * @file conversation.ts
 * @description 会話の 1 往復の記録と、LLM へ送る履歴の組み立て。
 */
import type { ComparedMove } from "../types";
import type { Choice } from "./choices";
import type { WireMessage, WireToolCall } from "./client";
import { systemPrompt } from "./prompt";
import type { NamedMove } from "./tools";

/** 返答の中で起きたこと。LLM の発言か、tool の結果 */
export type ConversationStep =
  | { kind: "assistant"; text: string; toolCalls: WireToolCall[] }
  | { kind: "tool"; callId: string; name: string; content: string; revision: number };

/** 返答に出てきた手。revision は、その番号が使える盤面 */
export type KnownMove = NamedMove & { revision: number };

/** 質問 1 つと、その返答 */
export interface ChatTurn {
  id: number;
  /** 質問したときの盤面 */
  revision: number;
  /** 画面に出す質問 */
  question: string;
  /** 見ている欄と対象を添えて、LLM へ送る質問 */
  prompt: string;
  contextLabel: string;
  steps: ConversationStep[];
  text: string;
  choices: Choice[];
  comparison: ComparedMove[] | null;
  moves: Record<string, KnownMove>;
  status: "streaming" | "done" | "error" | "stopped";
  error: string | null;
  /** 返答の途中で盤面が変わったか */
  boardChanged: boolean;
}

export const OMITTED_RESULT = "（古い盤面の結果なので省略しました）";
const NO_RESULT = "（中断したので結果はありません）";
const NO_ANSWER = "（返答は中断しました）";

interface WireOptions {
  /** 今の盤面。違う盤面の tool の結果は省く */
  revision: number;
  toolSupport: boolean;
  /** tool に対応しないモデルへ添える、盤面の情報 */
  snapshot: string | null;
}

/** 1 つの質問への返答を、LLM へ送る形にします。 */
const answerMessages = (turn: ChatTurn, { revision, toolSupport }: WireOptions): WireMessage[] => {
  const final: WireMessage = { role: "assistant", content: turn.text || NO_ANSWER };
  if (!toolSupport) return [final];

  const messages = turn.steps.flatMap((step): WireMessage[] => {
    if (step.kind !== "assistant") return [];
    if (step.toolCalls.length === 0) return [{ role: "assistant", content: step.text }];
    // 呼び出しには、必ず結果を 1 つずつ続ける。途中で止めて結果がないものも、対を崩さない
    const results = step.toolCalls.map(({ id }): WireMessage => {
      const result = turn.steps.find((other) => other.kind === "tool" && other.callId === id);
      const content = result?.kind !== "tool" ? NO_RESULT : contentOf(result, revision);
      return { role: "tool", tool_call_id: id, content };
    });
    return [
      { role: "assistant", content: step.text || null, tool_calls: step.toolCalls },
      ...results,
    ];
  });
  const ended = messages[messages.length - 1]?.role === "assistant";
  return turn.status === "streaming" || ended ? messages : [...messages, final];
};

const contentOf = (
  result: Extract<ConversationStep, { kind: "tool" }>,
  revision: number,
): string => (result.revision === revision ? result.content : OMITTED_RESULT);

/** これまでの会話を、LLM へ送る形に組み立てます。最後の会話は、いま答えを求めているものです。 */
export const buildWireMessages = (turns: ChatTurn[], options: WireOptions): WireMessage[] => {
  const { toolSupport, snapshot } = options;
  return [
    { role: "system", content: systemPrompt(toolSupport) },
    ...turns.flatMap((turn, i): WireMessage[] => {
      const isLast = i === turns.length - 1;
      const board = isLast && !toolSupport && snapshot ? `# 今の盤面\n${snapshot}\n\n` : "";
      const question: WireMessage = { role: "user", content: `${board}${turn.prompt}` };
      if (isLast && turn.steps.length === 0) return [question];
      return [question, ...answerMessages(turn, options)];
    }),
  ];
};
