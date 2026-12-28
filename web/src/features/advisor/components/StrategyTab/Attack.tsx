import { Stack, Text } from "@mantine/core";
import type { ReactNode } from "react";
import { formatCell, formatG, unitName } from "../../labels";
import type { AttackAdvice, AttackPlan, Prize } from "../../types";
import { UnitIcon } from "../icons";
import { mark } from "../parts.css";
import * as css from "./attack.css";
import { RatioBar, sidesOf } from "./RatioBar";

/** 兵種ごとの数。出てくる順 */
const countTypes = (units: { unit_type: string }[]): [string, number][] => {
  const counts = new Map<string, number>();
  for (const { unit_type } of units) counts.set(unit_type, (counts.get(unit_type) ?? 0) + 1);
  return [...counts];
};

interface SideProps {
  title: string;
  units: { unit_type: string }[];
  faction: string;
}

/** 片方の軍の部隊を、兵種ごとに絵と数で並べたもの */
const Side = ({ title, units, faction }: SideProps) => (
  <div className={css.side}>
    <span className={css.sideTitle}>
      {title} {units.length} 部隊
    </span>
    <ul className={css.units} aria-label={title}>
      {countTypes(units).map(([type, count]) => (
        <li key={type} className={css.unit}>
          <UnitIcon type={type} faction={faction} size={28} />
          {unitName(type)} ×{count}
        </li>
      ))}
    </ul>
  </div>
);

/** 見出しと値の 1 行 */
const Fact = ({ name, children }: { name: string; children: ReactNode }) => (
  <>
    <dt className={css.factName}>{name}</dt>
    <dd className={css.fact}>{children}</dd>
  </>
);

const Strike = ({ plan, faction }: { plan: AttackPlan; faction: string }) => {
  const sides = sidesOf(faction);
  const { at, landmark, prize, strikes, targets, dealt, received, own, enemy } = plan;
  const beaten = targets.filter(({ defeated }) => defeated).length;
  return (
    <Stack gap={8}>
      <div className={css.place}>
        <span className={mark.danger}>攻</span>
        {landmark ? `${landmark.terrain} ${formatCell(landmark.at)}` : formatCell(at)} の周り
      </div>
      <div className={css.sides}>
        <Side title="攻撃する部隊" units={strikes} faction={sides.own} />
        <Side title="狙う敵" units={targets} faction={sides.enemy} />
      </div>
      {/* 金額は、全員で攻撃したときの見込み */}
      <dl className={css.facts}>
        <Fact name="周りの戦力比">
          <RatioBar own={own} enemy={enemy} faction={faction} labelled />
        </Fact>
        <Fact name="与える損害">
          最大 {formatG(dealt)}
          {beaten > 0 && `（${beaten} 部隊を撃破）`}
        </Fact>
        <Fact name="反撃の損害">
          {received > 0 ? `約 ${formatG(received)}` : "なし"}
          {received > dealt && "（割に合わない）"}
        </Fact>
        {prize && (
          <Fact name="次の狙い">
            {prize.terrain} {formatCell(prize.at)}
            {prize.reason && <span className={css.reason}>{prize.reason}</span>}
          </Fact>
        )}
      </dl>
    </Stack>
  );
};

/** 攻撃が届く敵がいないときの、次に向かう拠点 */
const Advance = ({ prize }: { prize: Prize | null }) => (
  <Stack gap={8}>
    {prize && (
      <div className={css.place}>
        <span className={mark.danger}>次</span>
        {prize.terrain} {formatCell(prize.at)} へ進む
      </div>
    )}
    {prize?.reason && <Text size="sm">{prize.reason}</Text>}
    <Text size="sm" c="dimmed">
      攻撃が届く敵はいません。
    </Text>
  </Stack>
);

/**
 * 攻める場所のコンポーネント
 * 1 か所だけを答えます。選ぶ操作はなく、マップには最初から印が出ています。
 */
export const Attack = ({ attack, faction }: { attack: AttackAdvice; faction: string }) => {
  switch (attack.status) {
    case "strike":
      return <Strike plan={attack.value} faction={faction} />;
    case "advance":
      return <Advance prize={attack.value} />;
    case "done":
      return (
        <Text size="sm" c="dimmed">
          動ける部隊はもういません。
        </Text>
      );
  }
};
