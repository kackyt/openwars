import { Button, Text } from "@mantine/core";
import { useState } from "react";
import { formatCell, unitLabel } from "../../labels";
import { type BoardView, hpText } from "../../overlay/model";
import { useAdvisorStore } from "../../store/advisorStore";
import type { BoardAnalysis, UnitThreatView } from "../../types";
import { UnitIcon } from "../icons";
import { list, mark } from "../parts.css";
import { Section } from "../Section";
import { TargetRow } from "../TargetRow";
import { LayerSwitch } from "./LayerSwitch";

const TITLE = "危ない部隊";

interface ThreatRowProps {
  threat: UnitThreatView;
  board: BoardView;
  selected: boolean;
}

const ThreatRow = ({ threat, board, selected }: ThreatRowProps) => {
  const unit = board.units.find(({ id }) => id === threat.unit);
  const { attackers_to_kill: needed } = threat;
  return (
    <TargetRow
      target={{ kind: "unit", id: threat.unit }}
      selected={selected}
      mark={<span className={threat.predicted_loss ? mark.danger : mark.caution}>!</span>}
      icon={unit && <UnitIcon type={unit.type} faction={unit.faction} />}
      result={
        <Text span size="xs" ta="right">
          <Text span size="xs" c="dimmed" display="block">
            一番痛い 1 発
          </Text>
          HP {hpText(threat.hardest_hit).text}
        </Text>
      }
    >
      <Text span size="sm">
        {unit ? unitLabel(unit) : formatCell(threat.at)}
      </Text>
      <Text span size="xs" c="dimmed" display="block">
        {needed === null
          ? "全部に攻撃されても残る見込み（乱数を除く）"
          : `敵 ${needed} 部隊で倒される`}
      </Text>
    </TargetRow>
  );
};

interface ThreatsProps {
  analysis: BoardAnalysis;
  board: BoardView;
}

/**
 * 危ない部隊のコンポーネント
 * 今の配置で手番を終えた場合に、次の敵手番で倒されそうな部隊を出します。
 * 攻撃は届くが倒されにくい部隊は、数が多いので、開いたときだけ並べます。
 */
export const Threats = ({ analysis, board }: ThreatsProps) => {
  const [expanded, setExpanded] = useState(false);
  const pinned = useAdvisorStore((state) => state.pinned);
  const selected = ({ unit }: UnitThreatView) => pinned?.kind === "unit" && pinned.id === unit;
  const { unit_threats: threats, threat_cells: reached } = analysis;
  const lost = threats.filter(({ predicted_loss }) => predicted_loss);
  const safe = threats.filter(({ predicted_loss }) => !predicted_loss);
  // 選んだ部隊は、たたんでも隠さない
  const shown = [...lost, ...(expanded ? safe : safe.filter(selected))];
  return (
    <Section
      title={TITLE}
      action={reached.length > 0 && <LayerSwitch layer="threat" section={TITLE} />}
    >
      <Text size="xs" c="dimmed">
        今の配置で手番を終えた場合の予測。線の内側に敵の攻撃が届きます（薄い橙 1 部隊、橙 2〜3、赤 4
        以上）。
      </Text>
      {lost.length === 0 && (
        <Text size="sm" c="dimmed">
          倒されそうな部隊はありません。
        </Text>
      )}
      {shown.length > 0 && (
        <ul className={list} aria-label={TITLE}>
          {shown.map((threat) => (
            <ThreatRow
              key={threat.unit}
              threat={threat}
              board={board}
              selected={selected(threat)}
            />
          ))}
        </ul>
      )}
      {safe.length > 0 && (
        <Button
          size="compact-xs"
          variant="subtle"
          aria-expanded={expanded}
          onClick={() => setExpanded(!expanded)}
        >
          {expanded ? "倒されそうな部隊だけに戻す" : `倒されにくい部隊も見る（${safe.length}）`}
        </Button>
      )}
    </Section>
  );
};
