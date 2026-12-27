import { Stack, Text, Title } from "@mantine/core";
import { useBoardView, useSelectedMove } from "../../hooks";
import { KILL_TEXT } from "../../labels";
import { sameMove } from "../../moves";
import type { BoardView } from "../../overlay/model";
import { useAdvisorStore } from "../../store/advisorStore";
import type { BoardAnalysis, Candidate } from "../../types";
import { AnswerView } from "../AnswerView";
import { CompareTable } from "../CompareTable";
import { MoveDetail } from "../MoveDetail";
import { list } from "../parts.css";
import { TargetRow } from "../TargetRow";
import { CandidateTable } from "./CandidateTable";
import * as css from "./index.css";
import { CompareBox, MoveIcon, PlanFlag } from "./parts";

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
  // 点数で比べずに決めた手は、一覧の札と同じ「作戦」の名前で説明する
  const isPlan = !!reason?.recorded && candidate?.score == null;
  const reasonTitle = isPlan ? "作戦の意図" : "おすすめの理由";

  return (
    <Stack gap="xs">
      <Title order={3} size="sm">
        {`${heading}${label}`}
      </Title>
      {selected.facts && <MoveDetail move={selected.move} facts={selected.facts} board={board} />}
      {reason && (
        <div role="note" aria-label={reasonTitle} className={css.reason}>
          <div className={css.reasonTitle}>
            {isPlan && <PlanFlag />}
            {reasonTitle}
          </div>
          <Text size="sm">{reason.summary}</Text>
        </div>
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
 * おすすめの手と理由、ほかの候補、手の比較を出します。LLM は使いません。
 */
export const RecommendTab = () => {
  const answer = useAdvisorStore((state) => state.candidates);
  const analysis = useAdvisorStore((state) => state.analysis.value);
  const board = useBoardView();

  return (
    <AnswerView answer={answer}>
      {(candidates) => (
        <Stack gap="md">
          <SelectedMove candidates={candidates} board={board} />
          <CandidateTable candidates={candidates} board={board} />
          <Comparison />
          {analysis && <Opportunities analysis={analysis} candidates={candidates} board={board} />}
        </Stack>
      )}
    </AnswerView>
  );
};
