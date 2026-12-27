import { formatG } from "../../labels";
import type { BoardAnalysis } from "../../types";
import { Section } from "../Section";
import { RatioBar, sidesOf } from "./RatioBar";
import * as css from "./standing.css";

/** 総合評価の段。左から、自軍の側、互角、敵軍の側 */
const VERDICTS = [
  { side: "own", label: "自軍優勢" },
  { side: null, label: "互角" },
  { side: "enemy", label: "敵軍優勢" },
] as const;

/**
 * 総合評価の目盛り。点数は自軍から見た差で桁が大きく、大きさを比べる尺度がないので、
 * どちらが優勢かだけを示す。
 */
const Verdict = ({ score, faction }: { score: number; faction: string }) => {
  const current = VERDICTS[1 - Math.sign(score)];
  const sides = sidesOf(faction);
  return (
    <div
      role="img"
      aria-label={`総合評価: ${current.label}`}
      title="拠点や支配している範囲も含めた判断です"
      className={css.scale}
    >
      {VERDICTS.map(({ side, label }) => {
        const active = label === current.label;
        const color = side ? css.fill[sides[side]] : css.even;
        return (
          <span
            key={label}
            data-active={active}
            className={active ? `${css.step} ${color}` : css.step}
          >
            {label}
          </span>
        );
      })}
    </div>
  );
};

interface StandingProps {
  analysis: BoardAnalysis;
  faction: string;
}

/** 両軍の形勢。場所に関わらないので、マップでなく目盛りとバーで並べる */
export const Standing = ({ analysis, faction }: StandingProps) => {
  const { own, enemy } = analysis;
  const sides = sidesOf(faction);
  const total = own.army_value + enemy.army_value;
  const share = total === 0 ? null : Math.round((100 * own.army_value) / total);
  /** 戦力比の行は、合計 100 の値を大きく出し、部隊の総額を下に添える */
  const power = (percent: number | null, value: number) => (
    <>
      {percent !== null && <span className={css.percent}>{percent}</span>}
      {formatG(value)}
    </>
  );
  const rows = [
    {
      name: "戦力比",
      of: (side: typeof own) => side.army_value,
      left: power(share, own.army_value),
      right: power(share === null ? null : 100 - share, enemy.army_value),
    },
    {
      name: "収入（1 手番）",
      of: (side: typeof own) => side.income,
      left: formatG(own.income),
      right: formatG(enemy.income),
    },
    {
      name: "拠点",
      of: (side: typeof own) => side.properties,
      left: own.properties,
      right: enemy.properties,
    },
  ];
  return (
    <Section title="形勢判断">
      <Verdict score={analysis.v4_score.total_score} faction={faction} />
      <div className={css.chips}>
        <span className={css.chip[sides.own]}>自軍</span>
        <span className={css.chip[sides.enemy]}>敵軍</span>
      </div>
      <table aria-label="形勢" className={css.table}>
        <tbody>
          {rows.map(({ name, of, left, right }) => (
            <tr key={name}>
              <td className={css.value}>{left}</td>
              <th scope="row" className={css.meter}>
                <span className={css.name}>{name}</span>
                <RatioBar own={of(own)} enemy={of(enemy)} faction={faction} />
              </th>
              <td className={css.value}>{right}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </Section>
  );
};
