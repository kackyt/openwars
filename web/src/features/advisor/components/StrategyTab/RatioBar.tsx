import { FACTION_BLUE, FACTION_GREEN } from "../../../../constants/mappings";
import * as css from "./standing.css";

export type Faction = keyof typeof css.fill;

/** 盤面の陣営から、両軍の色の名前を決める */
export const sidesOf = (faction: string): { own: Faction; enemy: Faction } =>
  faction === FACTION_BLUE
    ? { own: FACTION_BLUE, enemy: FACTION_GREEN }
    : { own: FACTION_GREEN, enemy: FACTION_BLUE };

interface RatioBarProps {
  own: number;
  enemy: number;
  faction: string;
  /** バーの左右に、合計 100 の値を添える */
  labelled?: boolean;
}

/**
 * 両軍の比率のバーコンポーネント
 * 左を自軍、右を敵軍の色で塗り分け、中央に互角の目印を置きます。両軍とも 0 なら比率はありません。
 */
export const RatioBar = ({ own, enemy, faction, labelled = false }: RatioBarProps) => {
  if (own + enemy === 0) return <span className={css.none}>部隊なし</span>;
  const share = Math.round((100 * own) / (own + enemy));
  const sides = sidesOf(faction);
  const bar = (
    <span className={css.track}>
      {(["own", "enemy"] as const).map((side) => (
        <span
          key={side}
          data-side={side}
          data-faction={sides[side]}
          className={css.fill[sides[side]]}
          style={{ width: `${side === "own" ? share : 100 - share}%` }}
        />
      ))}
      <span className={css.middle} />
    </span>
  );
  return (
    <span
      role="img"
      aria-label={`自軍 ${share} : 敵軍 ${100 - share}`}
      className={labelled ? css.ratio : undefined}
      style={labelled ? undefined : { display: "block" }}
    >
      {labelled && <span className={css.share}>{share}</span>}
      {bar}
      {labelled && <span className={css.share}>{100 - share}</span>}
    </span>
  );
};
