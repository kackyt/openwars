/**
 * @file labels.ts
 * @description エンジンの答えにある種類の名前に、画面に出す日本語を対応させます。
 */
import { TERRAIN_MAP, UNIT_MAP } from "../../constants/mappings";
import type { PropertyData, UnitData } from "../../types/game";
import { sameCell } from "./moves";
import type { Cell, ComparedOption, CounterStatus, IllegalMove, KillChance } from "./types";

export const KILL_TEXT: Record<KillChance, string> = {
  certain: "確実に倒せる",
  possible: "乱数しだいで倒せる",
  impossible: "この攻撃だけでは倒せない",
};

export const COUNTER_TEXT: Record<CounterStatus, string> = {
  received: "反撃あり",
  indirect_attack: "反撃なし（間接攻撃）",
  cannot_counter: "反撃なし（相手は反撃できない）",
};

export const ILLEGAL_TEXT: Record<IllegalMove, string> = {
  not_your_unit: "自軍の部隊ではありません",
  unknown_unit: "その部隊はいません",
  already_acted: "行動済みです",
  out_of_move_range: "移動範囲の外です",
  out_of_attack_range: "攻撃が届きません",
  indirect_after_move: "間接攻撃は、移動した手番には撃てません",
  not_capturable: "占領できる拠点ではありません",
  invalid_partner: "その相手には実行できません",
  facility_unavailable: "その施設では今は作れません",
  unit_not_producible: "その施設では作れない部隊です",
  insufficient_funds: "資金が足りません",
};

export const RELATION_TEXT: Record<ComparedOption["relation"], string> = {
  first: "1 位の手",
  same_unit: "同じ部隊の別の手",
  other_unit: "別の部隊の手",
  other_type: "別の兵種",
  other_site: "別の施設",
  without_it: "買わない場合",
};

export const unitName = (type: string): string => UNIT_MAP[type] ?? type;

export const formatG = (value: number): string => `${value.toLocaleString("ja-JP")}G`;

export const formatCell = ({ x, y }: Cell): string => `(${x},${y})`;

/** 部隊を、兵種と座標で呼びます。 */
export const unitLabel = (unit: UnitData): string => `${unitName(unit.type)} ${formatCell(unit)}`;

export const propertyAt = (properties: PropertyData[], at: Cell): PropertyData | null =>
  properties.find((property) => sameCell(property, at)) ?? null;

/** 拠点を、種類と座標で呼びます。 */
export const propertyLabel = (property: PropertyData): string =>
  `${TERRAIN_MAP[property.type] ?? property.type} ${formatCell(property)}`;
