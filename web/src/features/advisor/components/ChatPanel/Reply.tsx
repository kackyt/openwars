import { Button, Loader, Stack, Text } from "@mantine/core";
import { useGameStore } from "../../../../store/gameStore";
import type { Choice } from "../../llm/choices";
import type { ChatTurn } from "../../llm/conversation";
import { parseReply, type Ref, type ReplyBlock } from "../../llm/reply";
import { useAdvisorStore } from "../../store/advisorStore";
import { useChatStore } from "../../store/chatStore";
import { CompareTable } from "../CompareTable";
import { DecisionRecord } from "../DecisionRecord";
import { chips, messages } from "./index.css";

/** 返答の中の部隊、拠点、手の札。触れている間、マップでそれだけを示します。 */
const Chip = ({ target, label }: { target: Ref; label: string }) => {
  const touchRef = useAdvisorStore((state) => state.touchRef);
  const showRefs = useAdvisorStore((state) => state.showRefs);
  return (
    <button
      type="button"
      className={chips[target.kind]}
      onMouseEnter={() => touchRef(target)}
      onMouseLeave={() => touchRef(null)}
      onFocus={() => touchRef(target)}
      onBlur={() => touchRef(null)}
      onClick={() => showRefs([target])}
    >
      {label}
    </button>
  );
};

const Block = ({ block }: { block: ReplyBlock }) => {
  const segments = block.segments.map((segment, i) =>
    segment.kind === "text" ? (
      segment.text
    ) : (
      // biome-ignore lint/suspicious/noArrayIndexKey: 同じ札が何度も出ることがあり、並びは変わらない
      <Chip key={i} target={segment.ref} label={segment.label} />
    ),
  );
  if (block.voice === "answer") return <div className={messages.answer}>{segments}</div>;
  const title = "LLM の見立て（V4 の戦略とは別の意見です）";
  return (
    <div role="note" aria-label={title} className={messages.opinion}>
      <Text size="xs" c="grape.3">
        {title}
      </Text>
      {segments}
    </div>
  );
};

/** 返答を待っている間に、何をしているか */
const progressText = ({ steps }: ChatTurn): string =>
  steps.length > 0 ? "盤面を調べています…" : "考え中…";

interface ReplyProps {
  turn: ChatTurn;
  isLast: boolean;
}

/** 質問 1 つと、その返答のコンポーネント。 */
export const Reply = ({ turn, isLast }: ReplyProps) => {
  const units = useGameStore((state) => state.unitData);
  const properties = useGameStore((state) => state.propertyData);
  const revision = useAdvisorStore((state) => state.revision);
  const choose = useChatStore((state) => state.choose);

  const streaming = turn.status === "streaming";
  const blocks = parseReply(turn.text, { units, properties, moves: turn.moves }, streaming);
  const records = Object.entries(turn.moves).filter(([, { reason }]) => reason);
  // 手の番号は、その盤面でしか使えない
  const usable = (choice: Choice) => {
    if (choice.kind === "question") return true;
    const ids = choice.kind === "compare" ? choice.moveIds : [choice.moveId ?? []].flat();
    return ids.every((id) => turn.moves[id]?.revision === revision);
  };

  return (
    <article>
      <div className={messages.question}>
        <Text size="xs" c="dimmed">
          {turn.contextLabel}
        </Text>
        {turn.question}
      </div>
      {blocks.map((block, i) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: 届くたびに後ろへ伸びるだけで、並びは変わらない
        <Block key={i} block={block} />
      ))}
      {streaming && (
        <Text size="xs" c="dimmed">
          <Loader size={10} mr={6} />
          {progressText(turn)}
        </Text>
      )}
      {turn.boardChanged && (
        <Text size="xs" c="yellow">
          盤面が変わりました。この返答は、前の盤面についてのものかもしれません。
        </Text>
      )}
      {turn.status === "stopped" && (
        <Text size="xs" c="dimmed">
          止めました。
        </Text>
      )}
      {turn.error && (
        <Text size="sm" c="red" role="alert">
          {turn.error}
        </Text>
      )}
      {!streaming && (
        <Stack gap={6}>
          {turn.comparison && <CompareTable moves={turn.comparison} />}
          {records.map(([id, { reason, label }]) =>
            reason ? (
              <div key={id}>
                <Text size="xs" c="dimmed">
                  V4 の手: {label}
                </Text>
                <DecisionRecord reason={reason} />
              </div>
            ) : null,
          )}
          {isLast &&
            turn.choices.filter(usable).map((choice) => (
              <Button
                key={choice.label}
                variant="default"
                size="xs"
                justify="flex-start"
                h="auto"
                py={6}
                styles={{ label: { whiteSpace: "normal", textAlign: "left" } }}
                onClick={() => void choose(choice)}
              >
                {choice.label}
              </Button>
            ))}
        </Stack>
      )}
    </article>
  );
};
