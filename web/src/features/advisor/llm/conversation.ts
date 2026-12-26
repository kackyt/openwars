/**
 * @file conversation.ts
 * @description 会話の 1 往復の記録と、LLM へ送る履歴の組み立て。
 */
import type { ComparedMove } from "../types";
import type { Choice } from "./choices";
import type { WireMessage, WireToolCall } from "./client";
import { systemPrompt } from "./prompt";
import type { ReplyBlock } from "./reply";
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
  /**
   * 終わった返答を、そのときの盤面で文と札に分けたもの。届いている途中は null。
   * 部隊が動いたり倒されたりしても、前の返答の文が書き変わらないように取っておく
   */
  blocks: ReplyBlock[] | null;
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

/** 接続先が JSON として読める引数。引数のない tool に、空文字を書くモデルがある */
const readableArguments = (text: string): string => {
  try {
    const value: unknown = JSON.parse(text);
    return value && typeof value === "object" ? text : "{}";
  } catch {
    return "{}";
  }
};

const contentOf = (
  result: Extract<ConversationStep, { kind: "tool" }> | undefined,
  revision: number,
): string => {
  if (!result) return NO_RESULT;
  return result.revision === revision ? result.content : OMITTED_RESULT;
};

/** 往復で送る発言に入らない、返答の残り。途中で切れて届いた分など */
const remainingText = (turn: ChatTurn): string => {
  const sent = turn.steps
    .flatMap((step) => (step.kind === "assistant" && step.text ? [step.text] : []))
    .join("\n\n");
  return turn.text.startsWith(sent) ? turn.text.slice(sent.length).trim() : "";
};

/** 1 つの質問への返答を、LLM へ送る形にします。 */
const answerMessages = (turn: ChatTurn, { revision, toolSupport }: WireOptions): WireMessage[] => {
  if (!toolSupport) return [{ role: "assistant", content: turn.text || NO_ANSWER }];

  const messages = turn.steps.flatMap((step, i): WireMessage[] => {
    if (step.kind !== "assistant") return [];
    if (step.toolCalls.length === 0) {
      return step.text ? [{ role: "assistant", content: step.text }] : [];
    }
    // 結果は、この呼び出しから次の発言までの間にある。往復ごとに同じ ID を使う接続先があるので、
    // 会話全体からは探さない
    const next = turn.steps.findIndex((other, k) => k > i && other.kind === "assistant");
    const results = turn.steps
      .slice(i + 1, next < 0 ? undefined : next)
      .filter((other) => other.kind === "tool");
    return [
      {
        role: "assistant",
        content: step.text || null,
        tool_calls: step.toolCalls.map((call) => ({
          ...call,
          function: {
            ...call.function,
            arguments: readableArguments(call.function.arguments),
          },
        })),
      },
      // 呼び出しには、必ず結果を 1 つずつ続ける。途中で止めて結果がないものも、対を崩さない
      ...step.toolCalls.map(
        ({ id }): WireMessage => ({
          role: "tool",
          tool_call_id: id,
          content: contentOf(
            results.find(({ callId }) => callId === id),
            revision,
          ),
        }),
      ),
    ];
  });
  if (turn.status === "streaming") return messages;

  const rest = remainingText(turn);
  if (rest) return [...messages, { role: "assistant", content: rest }];
  const spoken = turn.steps.filter((step) => step.kind === "assistant").pop()?.text;
  // 質問が 2 つ続かないように、返答がなかったことを挟む
  return spoken ? messages : [...messages, { role: "assistant", content: NO_ANSWER }];
};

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
