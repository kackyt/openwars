import { TERRAIN_CAPITAL, UNIT_IMAGE_MAP } from "../../../constants/mappings";
import type { PropertyData } from "../../../types/game";

interface UnitIconProps {
  type: string;
  faction: string;
  size?: number;
}

/** 部隊の絵。名前は隣の文字で伝えるので、読み上げの対象にしません。 */
export const UnitIcon = ({ type, faction, size = 32 }: UnitIconProps) => (
  <img
    src={`/assets/units/${faction}/${UNIT_IMAGE_MAP[type] ?? "infantry"}.png`}
    width={size}
    height={size}
    alt=""
  />
);

interface PropertyIconProps {
  property: Pick<PropertyData, "type" | "owner">;
  size?: number;
}

/** 拠点の絵。 */
export const PropertyIcon = ({ property, size = 32 }: PropertyIconProps) => (
  <img
    src={`/assets/properties/${property.owner}/${
      property.type === TERRAIN_CAPITAL ? "hq" : property.type
    }.png`}
    width={size}
    height={size}
    alt=""
  />
);
