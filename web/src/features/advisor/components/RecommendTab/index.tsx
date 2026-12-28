import { Group, Stack, Text, Title } from "@mantine/core";
import { useEffect, useRef } from "react";
import { useBoardView, useSelectedMove } from "../../hooks";
import { KILL_TEXT } from "../../labels";
import { sameMove } from "../../moves";
import type { BoardView } from "../../overlay/model";
import { useAdvisorStore } from "../../store/advisorStore";
import { useExecutionStore } from "../../store/executionStore";
import type { BoardAnalysis, Candidate } from "../../types";
import { AnswerView } from "../AnswerView";
import { CompareTable } from "../CompareTable";
import { DelegateButton, DelegationLog, ExecuteButton, ExecutionError } from "../Execution";
import { MoveDetail } from "../MoveDetail";
import { list } from "../parts.css";
import { Section } from "../Section";
import { TargetRow } from "../TargetRow";
import { CandidateTable } from "./CandidateTable";
import * as css from "./index.css";
import { CompareBox, MoveIcon, PlanFlag } from "./parts";

/** 選んでいる手の、結果と理由と、実行のボタン */
const SelectedMove = ({ candidates, board }: { candidates: Candidate[]; board: BoardView }) => {
  const selected = useSelectedMove();
  const analysis = useAdvisorStore((state) => state.analysis.value);
  const revision = useAdvisorStore((state) => state.revision);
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
      <Group gap="xs">
        <ExecuteButton move={selected.move} revision={revision} />
        {/* おすすめが手番の終了なら、任せる手が残っていない */}
        {candidates[0]?.move.kind !== "end_turn" && <DelegateButton />}
      </Group>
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
    <Section title="ほかにできる攻撃と占領">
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
    </Section>
  );
};

interface OpportunitiesProps {
  analysis: BoardAnalysis;
  candidates: Candidate[];
  board: BoardView;
}

const Comparison = () => {
  const comparison = useAdvisorStore((state) => state.comparison);
  const compareList = useAdvisorStore((state) => state.compareList);
  const revision = useAdvisorStore((state) => state.revision);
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
  if (!comparison.value) return null;
  return (
    <CompareTable
      moves={comparison.value}
      // 答えは、選んだ手と同じ順に並ぶ
      renderAction={({ label }, i) => (
        <ExecuteButton move={compareList[i]} revision={revision} label={label} size="compact-xs" />
      )}
    />
  );
};

/**
 * おすすめの欄コンポーネント
 * おすすめの手と理由、ほかの候補、手の比較、任せて打った手を出します。LLM は使いません。
 */
export const RecommendTab = () => {
  const answer = useAdvisorStore((state) => state.candidates);
  const analysis = useAdvisorStore((state) => state.analysis.value);
  const board = useBoardView();
  const delegating = useExecutionStore((state) => state.running === "delegation");
  const isFinished = useExecutionStore((state) => state.outcome === "done");
  const top = useRef<HTMLDivElement>(null);
  const wasDelegating = useRef(delegating);

  // 任せている間は一覧の末尾を追っている。終わったら、結果か次の手を出す先頭へ戻す
  useEffect(() => {
    if (wasDelegating.current && !delegating) top.current?.scrollIntoView?.();
    wasDelegating.current = delegating;
  }, [delegating]);

  if (delegating) return <DelegationLog />;
  return (
    <Stack gap="md" ref={top}>
      <ExecutionError />
      {/* 打ち終えたら任せた手を、途中で止めたら次の手を、先に見せる */}
      {isFinished && <DelegationLog />}
      <AnswerView answer={answer}>
        {(candidates) => (
          <Stack gap="md">
            <SelectedMove candidates={candidates} board={board} />
            <CandidateTable candidates={candidates} board={board} />
            <Comparison />
            {analysis && (
              <Opportunities analysis={analysis} candidates={candidates} board={board} />
            )}
          </Stack>
        )}
      </AnswerView>
      {!isFinished && <DelegationLog />}
    </Stack>
  );
};
