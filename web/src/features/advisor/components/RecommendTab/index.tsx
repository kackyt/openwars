import { Checkbox, Stack, Text, Title } from "@mantine/core";
import { useGameStore } from "../../../../store/gameStore";
import { useBoardView, useSelectedMove } from "../../hooks";
import { KILL_TEXT } from "../../labels";
import { sameMove } from "../../moves";
import { type BoardView, hpText } from "../../overlay/model";
import { canAsk, useAdvisorStore } from "../../store/advisorStore";
import type { BoardAnalysis, Candidate, MoveFacts, ProposedMove } from "../../types";
import { AnswerView } from "../AnswerView";
import { CompareTable } from "../CompareTable";
import { DecisionRecord } from "../DecisionRecord";
import { UnitIcon } from "../icons";
import { MoveDetail } from "../MoveDetail";
import { list, mark } from "../parts.css";
import { TargetRow } from "../TargetRow";

/** 手をする部隊か、作る部隊の絵 */
const MoveIcon = ({ move, board }: { move: ProposedMove; board: BoardView }) => {
  if (move.kind === "end_turn") return null;
  const type =
    move.kind === "produce" ? move.unit_type : board.units.find(({ id }) => id === move.unit)?.type;
  return type ? <UnitIcon type={type} faction={board.faction} /> : null;
};

/** 行の右端に出す、手の結果 */
const resultText = ({ combat, capture }: MoveFacts): string | null => {
  if (combat) return `敵 HP ${hpText(combat.enemy).text}`;
  if (capture) return `耐久 ${capture.points_before} → ${capture.points_after}`;
  return null;
};

const CompareBox = ({ move, label }: { move: ProposedMove; label: string }) => {
  const compareList = useAdvisorStore((state) => state.compareList);
  const toggleCompare = useAdvisorStore((state) => state.toggleCompare);
  const askable = useGameStore(canAsk);
  const checked = compareList.some((other) => sameMove(other, move));
  return (
    <Checkbox
      size="xs"
      mr={6}
      aria-label={`${label}を比べる`}
      title="比べる"
      checked={checked}
      disabled={!askable}
      onChange={() => toggleCompare(move)}
    />
  );
};

/** 選んでいる手の、結果と理由 */
const SelectedMove = ({ candidates, board }: { candidates: Candidate[]; board: BoardView }) => {
  const selected = useSelectedMove();
  const analysis = useAdvisorStore((state) => state.analysis.value);
  if (!selected) return null;
  const candidate = candidates.find(({ move }) => sameMove(move, selected.move));
  const opportunities = [...(analysis?.kills ?? []), ...(analysis?.captures ?? [])];
  const label =
    candidate?.label ??
    opportunities.find(({ move }) => sameMove(move, selected.move))?.label ??
    "選んだ手";
  const heading = !candidate
    ? ""
    : candidate.rank === 1
      ? "おすすめ: "
      : `候補 ${candidate.rank}: `;
  const reason = candidate?.reason;

  return (
    <Stack gap="xs">
      <Title order={3} size="sm">
        {`${heading}${label}`}
      </Title>
      {selected.facts && <MoveDetail move={selected.move} facts={selected.facts} board={board} />}
      {reason ? (
        <>
          <Text size="sm">{reason.summary}</Text>
          <Text size="sm">{reason.detail_summary}</Text>
          <DecisionRecord reason={reason} />
        </>
      ) : (
        <Text size="xs" c="dimmed">
          V4 が選んだ手ではないので、判断の理由はありません。
        </Text>
      )}
    </Stack>
  );
};

/** 候補にない、撃破できる攻撃と、できる占領 */
const Opportunities = ({ analysis, candidates, board }: OpportunitiesProps) => {
  const pinned = useAdvisorStore((state) => state.pinned);
  const others = [...analysis.kills, ...analysis.captures].filter(
    ({ move }) => !candidates.some((candidate) => sameMove(candidate.move, move)),
  );
  if (others.length === 0) return null;
  return (
    <section>
      <Title order={4} size="xs" c="dimmed" mb={4}>
        ほかにできる攻撃と占領
      </Title>
      <ul className={list} aria-label="ほかにできる攻撃と占領">
        {others.map(({ move, label, kill }) => (
          <TargetRow
            key={label}
            target={{ kind: "move", move }}
            selected={pinned?.kind === "move" && sameMove(pinned.move, move)}
            icon={<MoveIcon move={move} board={board} />}
            result={
              <Text span size="xs" c="dimmed">
                {kill ? KILL_TEXT[kill] : null}
              </Text>
            }
            action={<CompareBox move={move} label={label} />}
          >
            <Text span size="sm">
              {label}
            </Text>
          </TargetRow>
        ))}
      </ul>
    </section>
  );
};

interface OpportunitiesProps {
  analysis: BoardAnalysis;
  candidates: Candidate[];
  board: BoardView;
}

const Comparison = () => {
  const comparison = useAdvisorStore((state) => state.comparison);
  if (comparison.status === "idle") {
    return (
      <Text size="xs" c="dimmed">
        2 つ以上の手に印を付けると、並べて比べます。
      </Text>
    );
  }
  if (comparison.status === "error") {
    return (
      <Text size="sm" role="alert">
        {comparison.message}
      </Text>
    );
  }
  return comparison.value ? <CompareTable moves={comparison.value} /> : null;
};

/**
 * おすすめの欄コンポーネント
 * V4 の手と理由、ほかの候補、手の比較を出します。LLM は使いません。
 */
export const RecommendTab = () => {
  const answer = useAdvisorStore((state) => state.candidates);
  const analysis = useAdvisorStore((state) => state.analysis.value);
  const selected = useSelectedMove();
  const board = useBoardView();

  return (
    <AnswerView answer={answer}>
      {(candidates) => (
        <Stack gap="md">
          <SelectedMove candidates={candidates} board={board} />
          <section>
            <Title order={4} size="xs" c="dimmed" mb={4}>
              候補
            </Title>
            <ul className={list} aria-label="候補">
              {candidates.map(({ move, label, rank, facts, move_id }) => (
                <TargetRow
                  key={move_id}
                  target={{ kind: "move", move }}
                  selected={!!selected && sameMove(selected.move, move)}
                  mark={<span className={mark.plain}>{rank}</span>}
                  icon={<MoveIcon move={move} board={board} />}
                  result={
                    <Text span size="xs">
                      {resultText(facts)}
                    </Text>
                  }
                  action={
                    move.kind === "end_turn" ? null : <CompareBox move={move} label={label} />
                  }
                >
                  <Text span size="sm">
                    {label}
                  </Text>
                </TargetRow>
              ))}
            </ul>
          </section>
          <Comparison />
          {analysis && <Opportunities analysis={analysis} candidates={candidates} board={board} />}
        </Stack>
      )}
    </AnswerView>
  );
};
