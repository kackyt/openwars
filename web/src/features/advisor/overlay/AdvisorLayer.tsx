import { CanvasTextMetrics, type Graphics, TextStyle } from "pixi.js";
import { useCallback } from "react";
import { ImageSprite } from "../../../components/game/ImageSprite";
import "../../../components/game/pixi";
import { UNIT_IMAGE_MAP } from "../../../constants/mappings";
import { TILE_SIZE } from "../../../constants/rendering";
import { useCameraStore } from "../../../store/cameraStore";
import { mapPixelSize } from "../../../utils/camera";
import { badgeCenter, cellCenter, drawAreas, drawArrows, drawBadges, drawBoxes } from "./draw";
import type { OverlayModel, Tone } from "./model";
import { cellCorner } from "./outline";
import { INK_COLOR, TONE_COLOR } from "./tone";

const DIM_COLOR = 0x05090d;
/** 拡大しても文字がぼやけないように、大きめに描いておく倍率 */
const TEXT_RESOLUTION = 3;
const BUBBLE_SIZE = 36;
const FONT = '"Segoe UI", "Yu Gothic UI", "Hiragino Sans", sans-serif';

const tones = Object.keys(TONE_COLOR) as Tone[];
const styles = (create: (tone: Tone) => TextStyle) =>
  Object.fromEntries(tones.map((tone) => [tone, create(tone)])) as Record<Tone, TextStyle>;

const LABEL_STYLES = styles(
  (tone) =>
    new TextStyle({
      fontFamily: FONT,
      fontSize: 20,
      fontWeight: "bold",
      fill: TONE_COLOR[tone],
      stroke: { color: 0x111111, width: 5, join: "round" },
    }),
);
const BADGE_STYLES = styles(
  (tone) =>
    new TextStyle({ fontFamily: FONT, fontSize: 14, fontWeight: "bold", fill: INK_COLOR[tone] }),
);

interface LayerProps {
  overlay: OverlayModel;
}

/** 部隊の下に重ねる印。盤面の暗さ、範囲、マスの枠 */
export const AdvisorUnderlay = ({ overlay }: LayerProps) => {
  const map = useCameraStore((state) => state.map);
  const { columns, rows, topology } = map;
  const { dim, areas, boxes } = overlay;

  return (
    <pixiGraphics
      draw={useCallback(
        (g: Graphics) => {
          g.clear();
          if (dim > 0) {
            const size = mapPixelSize(columns, rows, topology);
            g.rect(0, 0, size.width, size.height).fill({ color: DIM_COLOR, alpha: dim });
          }
          drawAreas(g, areas, topology);
          drawBoxes(g, boxes, topology);
        },
        [dim, areas, boxes, columns, rows, topology],
      )}
    />
  );
};

/** 部隊の上に重ねる印。矢印、動いた先の部隊、番号、HP の変化 */
export const AdvisorOverlay = ({ overlay }: LayerProps) => {
  const topology = useCameraStore((state) => state.map.topology);
  const { arrows, ghosts, badges, labels } = overlay;

  return (
    <pixiContainer>
      {ghosts.map(({ sprite, cell, bubble }) => {
        const corner = cellCorner(cell, topology);
        const image = `/assets/units/${sprite.faction}/${UNIT_IMAGE_MAP[sprite.unitType] ?? "infantry"}.png`;
        const key = `${sprite.unitType}-${cell.x}-${cell.y}`;
        if (!bubble) {
          return (
            <ImageSprite
              key={key}
              image={image}
              x={corner.x}
              y={corner.y}
              width={TILE_SIZE}
              height={TILE_SIZE}
              alpha={0.75}
            />
          );
        }
        // 作る部隊は、施設の下に吹き出しで出す
        return (
          <pixiContainer key={key} x={corner.x + 3} y={corner.y + TILE_SIZE + 5}>
            <pixiGraphics
              draw={(g) => {
                g.clear();
                g.roundRect(0, 0, TILE_SIZE - 6, BUBBLE_SIZE, 8)
                  .fill(0x1d2126)
                  .stroke({ width: 3, color: TONE_COLOR.own });
                g.poly([15, 0, 21, -7, 27, 0]).fill(TONE_COLOR.own);
              }}
            />
            <ImageSprite
              image={image}
              x={4}
              y={1}
              width={BUBBLE_SIZE - 2}
              height={BUBBLE_SIZE - 2}
            />
          </pixiContainer>
        );
      })}
      <pixiGraphics
        draw={useCallback(
          (g: Graphics) => {
            g.clear();
            drawArrows(g, arrows, topology);
          },
          [arrows, topology],
        )}
      />
      <pixiGraphics
        draw={useCallback(
          (g: Graphics) => {
            g.clear();
            drawBadges(g, badges, topology);
          },
          [badges, topology],
        )}
      />
      {badges.map(({ cell, text, shape, tone }) => {
        const center = badgeCenter(cell, shape, topology);
        return (
          <pixiText
            key={`${shape}-${cell.x}-${cell.y}-${text}`}
            text={text}
            style={BADGE_STYLES[tone]}
            anchor={0.5}
            x={center.x}
            y={center.y}
            resolution={TEXT_RESOLUTION}
          />
        );
      })}
      {labels.map(({ cell, text, tone, place }) => {
        const center = cellCenter(cell, topology);
        const offset = TILE_SIZE / 2 + 16;
        const style = LABEL_STYLES[tone];
        return (
          <pixiContainer
            key={`${cell.x}-${cell.y}-${place}-${text}`}
            x={center.x}
            y={center.y + (place === "above" ? -offset : offset)}
          >
            {/* ほかの印と重なっても読めるように、下地を敷く */}
            <pixiGraphics
              draw={(g) => {
                const { width, height } = CanvasTextMetrics.measureText(text, style);
                g.clear();
                g.roundRect(-width / 2 - 4, -height / 2, width + 8, height, 6).fill({
                  color: DIM_COLOR,
                  alpha: 0.8,
                });
              }}
            />
            <pixiText text={text} style={style} anchor={0.5} resolution={TEXT_RESOLUTION} />
          </pixiContainer>
        );
      })}
    </pixiContainer>
  );
};
