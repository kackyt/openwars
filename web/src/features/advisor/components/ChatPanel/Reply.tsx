import { Loader, Stack, Text } from "@mantine/core";
import { useGameStore } from "../../../../store/gameStore";
import type { ChatTurn } from "../../llm/conversation";
import { parseReply, type Ref, type ReplyBlock } from "../../llm/reply";
import { useAdvisorStore } from "../../store/advisorStore";
import { findKnownMove, useChatStore } from "../../store/chatStore";
import type { ComparedMove } from "../../types";
import { CompareTable } from "../CompareTable";
import { ExecuteButton } from "../Execution";
import { chips, messages } from "./index.css";

/** どの盤面とも一致しない番号 */
const OLD_BOARD = -1;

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
  const title = "LLM の見立て（おすすめとは別の意見です）";
  return (
    <div role="note" aria-label={title} className={messages.opinion}>
      <Text size="xs" c="grape.3">
        {title}
      </Text>
      {segments}
    </div>
  );
};

/** 比べた手を実行するボタン。返答の途中で盤面が変わった手は、押せないままにします。 */
const ComparedMoveAction = ({ turn, move }: { turn: ChatTurn; move: ComparedMove }) => {
  const known = useChatStore(({ turns }) =>
    move.move_id ? findKnownMove(turns, move.move_id) : undefined,
  );
  if (!known) return null;
  return (
    <ExecuteButton
      move={known.move}
      revision={turn.boardChanged ? OLD_BOARD : known.revision}
      label={move.label}
      size="compact-xs"
    />
  );
};

/** 返答を待っている間に、何をしているか */
const progressText = ({ steps }: ChatTurn): string =>
  steps.length > 0 ? "参謀が戦況を分析しています…" : "参謀が考えています…";

interface ReplyProps {
  turn: ChatTurn;
}

/** 質問 1 つと、その返答のコンポーネント。 */
export const Reply = ({ turn }: ReplyProps) => {
  const units = useGameStore((state) => state.unitData);
  const properties = useGameStore((state) => state.propertyData);

  const streaming = turn.status === "streaming";
  const blocks =
    turn.blocks ?? parseReply(turn.text, { units, properties, moves: turn.moves }, streaming);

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
          {turn.comparison && (
            <CompareTable
              moves={turn.comparison}
              renderAction={(move) => <ComparedMoveAction turn={turn} move={move} />}
            />
          )}
        </Stack>
      )}
    </article>
  );
};
