import { Switch } from "@mantine/core";
import type { StrategyLayers } from "../../overlay/strategy";
import { TONE_COLOR } from "../../overlay/tone";
import { useAdvisorStore } from "../../store/advisorStore";

/** マップの印の色。スイッチの色を合わせて、どの印のことか分かるようにする */
const TONES = {
  attack: "danger",
  threat: "caution",
  take: "gold",
  hold: "shield",
  make: "own",
} as const;

interface LayerSwitchProps {
  layer: keyof StrategyLayers;
  /** この欄の見出し。読み上げで、どの欄のスイッチか分かるようにする */
  section: string;
}

/** 欄の内容をマップに出すかどうかのスイッチ。その欄の見出しの右に置く */
export const LayerSwitch = ({ layer, section }: LayerSwitchProps) => {
  const shown = useAdvisorStore((state) => state.strategyLayers[layer]);
  const toggle = useAdvisorStore((state) => state.toggleStrategyLayer);
  return (
    <Switch
      size="xs"
      label="マップに表示"
      labelPosition="left"
      aria-label={`${section}をマップに表示`}
      color={`#${TONE_COLOR[TONES[layer]].toString(16).padStart(6, "0")}`}
      checked={shown}
      onChange={() => toggle(layer)}
    />
  );
};
