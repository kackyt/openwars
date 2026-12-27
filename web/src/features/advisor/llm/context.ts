/**
 * @file context.ts
 * @description 質問に自動で添える、見ている欄と選んでいる対象。
 */
import { useGameStore } from "../../../store/gameStore";
import { formatCell, propertyAt, propertyLabel, unitLabel } from "../labels";
import { sameCell, sameMove } from "../moves";
import { type AdvisorTab, type AdvisorTarget, useAdvisorStore } from "../store/advisorStore";
import type { Candidate, Cell, ProposedMove, Strategy } from "../types";
import { toJson } from "./view";

export const TAB_NAMES: Record<AdvisorTab, string> = {
  recommend: "おすすめ",
  strategy: "戦略",
  threat: "脅威",
};

export interface QuestionContext {
  /** 入力欄の上に出す、対象の名前 */
  label: string;
  /** LLM へ送る説明 */
  text: string;
}

const moveContext = (move: ProposedMove, candidates: Candidate[]): QuestionContext => {
  const candidate = candidates.find((other) => sameMove(other.move, move));
  if (!candidate) {
    return { label: "選んだ手", text: `候補の一覧にはない手 ${toJson(move)}` };
  }
  const name = candidate.rank === 1 ? "おすすめ" : `候補 ${candidate.rank}`;
  return {
    label: `${name}: ${candidate.label}`,
    text: `${name} ${candidate.label} [[move:${candidate.move_id}]]`,
  };
};

/** 画面のどの一覧の拠点か。戦略を求めていなければ、何も言わない */
const planNote = (
  strategy: Strategy | null,
  target: Extract<AdvisorTarget, { at: Cell }>,
): string => {
  if (!strategy) return "";
  const isTarget = ({ at }: { at: Cell }) => sameCell(at, target.at);
  if (target.kind === "defense") {
    const planned = strategy.defenses.status === "planned" ? strategy.defenses.value : [];
    if (planned.some(isTarget)) return "守りたい拠点 ";
    return strategy.other_threats.some(isTarget) ? "敵に取られそうな拠点 " : "";
  }
  const planned = strategy.captures.status === "planned" ? strategy.captures.value : [];
  const index = planned.findIndex(isTarget);
  if (index >= 0) return `取りたい拠点 ${index + 1} `;
  return strategy.other_captures.some(isTarget) ? "ほかに取れる拠点 " : "";
};

const targetContext = (target: AdvisorTarget): QuestionContext | null => {
  const { unitData, propertyData } = useGameStore.getState();
  const { candidates, strategy } = useAdvisorStore.getState();
  switch (target.kind) {
    case "move":
      return moveContext(target.move, candidates.value ?? []);
    case "unit": {
      const unit = unitData.find(({ id }) => id === target.id);
      if (!unit) return null;
      return { label: unitLabel(unit), text: `${unitLabel(unit)} [[unit:${unit.id}]]` };
    }
    case "region": {
      const label = `${formatCell(target.at)} 周辺`;
      return { label, text: label };
    }
    case "capture":
    case "defense": {
      const property = propertyAt(propertyData, target.at);
      if (!property) return null;
      const name = `${planNote(strategy.value, target)}${propertyLabel(property)}`;
      return { label: name, text: `${name} [[base:${property.x},${property.y}]]` };
    }
  }
};

/** 今の画面から、質問に添える説明を作ります。 */
export const questionContext = (): QuestionContext => {
  const { tab, pinned, candidates } = useAdvisorStore.getState();
  const screen = `[見ている欄: ${TAB_NAMES[tab]}]`;
  const target = pinned && targetContext(pinned);
  if (target) return { label: target.label, text: `${screen}\n[対象: ${target.text}]` };

  const label = `${TAB_NAMES[tab]}の画面`;
  const [first] = candidates.value ?? [];
  // 選んでいなくても、おすすめの欄では V4 の手を見ている
  if (tab !== "recommend" || !first) return { label, text: screen };
  const { text } = moveContext(first.move, candidates.value ?? []);
  return { label, text: `${screen}\n[表示している手: ${text}]` };
};
