import { Table, Text, Tooltip } from "@mantine/core";
import { useSelectedMove } from "../../hooks";
import { sameMove } from "../../moves";
import { type BoardView, hpText } from "../../overlay/model";
import { scoreShares } from "../../shares";
import { useAdvisorStore } from "../../store/advisorStore";
import type { Candidate, MoveFacts } from "../../types";
import { DelegateControls, ExecuteButton } from "../Execution";
import { mark } from "../parts.css";
import { Section } from "../Section";
import * as css from "./index.css";
import { CompareBox, MoveIcon, PlanFlag } from "./parts";

/** 結果の列に出す、変わるものの名前と値 */
const resultOf = ({ combat, capture }: MoveFacts): { name: string; value: string } | null => {
  if (combat) return { name: "敵 HP", value: hpText(combat.enemy).text };
  if (capture) return { name: "耐久", value: `${capture.points_before} → ${capture.points_after}` };
  return null;
};

/** 点数で比べずに決めた手の印。触れると、何のための手かを出す */
const PlanTag = ({ intent }: { intent: string }) => (
  <Tooltip label={<Text size="sm">{intent}</Text>} multiline w={280} withArrow>
    <span className={css.planTag}>
      <PlanFlag />
      作戦
    </span>
  </Tooltip>
);

/** 候補どうしで比べた評価。合計 100 のうちの割合を、棒の長さでも示す */
const Rating = ({ share }: { share: number }) => (
  <>
    <span className={css.ratingValue}>{share}</span>
    <span className={css.ratingTrack} aria-hidden="true">
      <span className={css.ratingBar} style={{ width: `${share}%` }} />
    </span>
  </>
);

interface CandidateTableProps {
  candidates: Candidate[];
  board: BoardView;
}

/**
 * 候補の表コンポーネント
 * おすすめを先頭に、評価と結果を列で見比べます。行に触れるとその手をマップに示し、押すと選びます。
 * 実行のボタンは手の表記の下に置き、右端の比較の印と押し間違えないように離します。
 */
export const CandidateTable = ({ candidates, board }: CandidateTableProps) => {
  const selected = useSelectedMove();
  const pin = useAdvisorStore((state) => state.pin);
  const hover = useAdvisorStore((state) => state.hover);
  const revision = useAdvisorStore((state) => state.revision);
  // 採点せずに選ばれた手には点数がない。補わずに、残りの手だけで分ける
  const scored = candidates.filter(({ score }) => score != null);
  const shares = scoreShares(scored.map(({ score }) => score ?? 0));
  const shareOf = new Map(scored.map(({ move_id }, index) => [move_id, shares[index]]));
  const hasPlan = candidates.some(({ score, reason }) => score == null && reason?.recorded);
  const hasResult = candidates.some(({ facts }) => resultOf(facts));

  return (
    <Section
      title="候補"
      // おすすめが手番の終了なら、任せる手が残っていない
      action={candidates[0]?.move.kind !== "end_turn" && <DelegateControls />}
    >
      <Table aria-label="候補" verticalSpacing={7} horizontalSpacing={5} className={css.table}>
        <Table.Thead>
          <Table.Tr>
            <Table.Th aria-label="順位" />
            <Table.Th>行動</Table.Th>
            <Table.Th className={css.ratingColumn}>評価</Table.Th>
            {hasResult && <Table.Th className={css.resultColumn}>結果</Table.Th>}
            <Table.Th className={css.compareColumn}>比較</Table.Th>
          </Table.Tr>
        </Table.Thead>
        <Table.Tbody>
          {candidates.map(({ move, label, rank, facts, move_id, reason }) => {
            const share = shareOf.get(move_id);
            const isSelected = !!selected && sameMove(selected.move, move);
            const target = { kind: "move", move } as const;
            const result = resultOf(facts);
            return (
              <Table.Tr
                key={move_id}
                className={css.row}
                data-selected={isSelected}
                onMouseEnter={() => hover(target)}
                onMouseLeave={() => hover(null)}
              >
                <Table.Td>
                  <span className={css.rankCell}>
                    <span className={mark.plain}>{rank}</span>
                    <MoveIcon move={move} board={board} />
                  </span>
                </Table.Td>
                <Table.Td>
                  <button
                    type="button"
                    className={css.move}
                    aria-pressed={isSelected}
                    onClick={() => pin(isSelected ? null : target)}
                    onFocus={() => hover(target)}
                    onBlur={() => hover(null)}
                  >
                    {label}
                  </button>
                  <div className={css.execute}>
                    <ExecuteButton move={move} revision={revision} label={label} />
                  </div>
                </Table.Td>
                <Table.Td>
                  {share !== undefined ? (
                    <Rating share={share} />
                  ) : // 意図の記録は、おすすめの手だけにある
                  reason?.recorded ? (
                    <PlanTag intent={reason.summary} />
                  ) : (
                    "—"
                  )}
                </Table.Td>
                {hasResult && (
                  <Table.Td>
                    {result ? (
                      <>
                        <span className={css.resultName}>{result.name}</span>
                        <span className={css.resultValue}>{result.value}</span>
                      </>
                    ) : (
                      "—"
                    )}
                  </Table.Td>
                )}
                <Table.Td className={css.above}>
                  {move.kind !== "end_turn" && <CompareBox move={move} label={label} />}
                </Table.Td>
              </Table.Tr>
            );
          })}
        </Table.Tbody>
      </Table>
      {hasPlan && (
        <Text size="xs" c="dimmed" mt={6}>
          「作戦」は、ほかの手と点数で比べずに決めた手です。触れると意図が出ます。
        </Text>
      )}
      {scored.length > 0 && (
        <Text size="xs" c="dimmed" mt={6}>
          評価の数字は、{hasPlan ? "作戦のほかの手" : "並んだ候補"}
          どうしの差を合計 100 に分けた値です。
        </Text>
      )}
    </Section>
  );
};
