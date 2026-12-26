import { SegmentedControl, Stack, Text } from "@mantine/core";
import { useBoardView } from "../../hooks";
import { formatCell, propertyAt, unitLabel } from "../../labels";
import { sameCell } from "../../moves";
import { type BoardView, hpText } from "../../overlay/model";
import type { ThreatStyle } from "../../overlay/threat";
import { useAdvisorStore } from "../../store/advisorStore";
import type { PropertyThreatView, UnitThreatView } from "../../types";
import { AnswerView } from "../AnswerView";
import { Assumptions } from "../Assumptions";
import { PropertyIcon, UnitIcon } from "../icons";
import { list, mark } from "../parts.css";
import { Section } from "../Section";
import { TargetRow } from "../TargetRow";

interface ThreatRowProps {
  threat: UnitThreatView;
  board: BoardView;
}

const ThreatRow = ({ threat, board }: ThreatRowProps) => {
  const pinned = useAdvisorStore((state) => state.pinned);
  const unit = board.units.find(({ id }) => id === threat.unit);
  const { attackers_to_kill: needed } = threat;
  return (
    <TargetRow
      target={{ kind: "unit", id: threat.unit }}
      selected={pinned?.kind === "unit" && pinned.id === threat.unit}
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
        {needed === null ? "全部に攻撃されても残る" : `敵 ${needed} 部隊で倒される`}
      </Text>
    </TargetRow>
  );
};

const PropertyRow = ({ threat, board }: { threat: PropertyThreatView; board: BoardView }) => {
  const pinned = useAdvisorStore((state) => state.pinned);
  const { at, terrain, turns } = threat;
  const property = propertyAt(board.properties, at);
  return (
    <TargetRow
      target={{ kind: "defense", at }}
      selected={pinned?.kind === "defense" && sameCell(pinned.at, at)}
      mark={<span className={mark.shield}>{turns}</span>}
      icon={property && <PropertyIcon property={property} />}
      result={
        <Text span size="xs">
          敵 約 {turns} 手番
        </Text>
      }
    >
      <Text span size="sm">
        {terrain} {formatCell(at)}
      </Text>
    </TargetRow>
  );
};

interface ThreatListProps {
  title: string;
  threats: UnitThreatView[];
  board: BoardView;
}

const ThreatList = ({ title, threats, board }: ThreatListProps) => (
  <Section title={`${title} ${threats.length}`}>
    {threats.length === 0 ? (
      <Text size="sm" c="dimmed">
        {title}はありません
      </Text>
    ) : (
      <ul className={list} aria-label={title}>
        {threats.map((threat) => (
          <ThreatRow key={threat.unit} threat={threat} board={board} />
        ))}
      </ul>
    )}
  </Section>
);

/**
 * 脅威の欄コンポーネント
 * 今の盤面のまま手番を終えた場合に、次の敵手番で危ない部隊と拠点を出します。
 */
export const ThreatTab = () => {
  const answer = useAdvisorStore((state) => state.analysis);
  const style = useAdvisorStore((state) => state.threatStyle);
  const setStyle = useAdvisorStore((state) => state.setThreatStyle);
  const board = useBoardView();

  return (
    <AnswerView answer={answer}>
      {({ unit_threats: threats, property_threats: properties, assumptions }) => (
        <Stack gap="md">
          <SegmentedControl
            size="xs"
            aria-label="攻撃が届く範囲の見せ方"
            value={style}
            onChange={(value) => setStyle(value as ThreatStyle)}
            data={[
              { value: "outline", label: "輪郭だけ" },
              { value: "fill", label: "塗りつぶし" },
            ]}
          />
          <Text size="xs" c="dimmed">
            線の内側に敵の攻撃が届きます。薄い橙は 1 部隊、橙は 2〜3 部隊、赤は 4 部隊以上です。
          </Text>
          <ThreatList
            title="倒されそうな部隊"
            threats={threats.filter(({ predicted_loss }) => predicted_loss)}
            board={board}
          />
          <ThreatList
            title="攻撃は届くが、倒されにくい部隊"
            threats={threats.filter(({ predicted_loss }) => !predicted_loss)}
            board={board}
          />
          {properties.length > 0 && (
            <Section title={`占領されそうな拠点 ${properties.length}`}>
              <ul className={list} aria-label="占領されそうな拠点">
                {properties.map((threat) => (
                  <PropertyRow key={formatCell(threat.at)} threat={threat} board={board} />
                ))}
              </ul>
            </Section>
          )}
          <Assumptions lines={assumptions} />
        </Stack>
      )}
    </AnswerView>
  );
};
