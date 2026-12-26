import { Container, Graphics, Sprite, Text } from "@pixi/react";
import { type Graphics as PixiGraphics, TextMetrics, TextStyle } from "pixi.js";
import { useCallback } from "react";
import { UNIT_IMAGE_MAP } from "../../../constants/mappings";
import { TILE_SIZE } from "../../../constants/rendering";
import { useCameraStore } from "../../../store/cameraStore";
import { mapPixelSize } from "../../../utils/camera";
import {
  badgeCenter,
  cellCenter,
  drawAreas,
  drawArrows,
  drawBadges,
  drawBands,
  drawBoxes,
} from "./draw";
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
      stroke: 0x111111,
      strokeThickness: 5,
      lineJoin: "round",
    }),
);
const BADGE_STYLES = styles(
  (tone) =>
    new TextStyle({ fontFamily: FONT, fontSize: 14, fontWeight: "bold", fill: INK_COLOR[tone] }),
);

interface LayerProps {
  overlay: OverlayModel;
}

/** 部隊の下に重ねる印。盤面の暗さ、範囲、帯、マスの枠 */
export const AdvisorUnderlay = ({ overlay }: LayerProps) => {
  const map = useCameraStore((state) => state.map);
  const { columns, rows, topology } = map;
  const { dim, areas, bands, boxes } = overlay;

  return (
    <Graphics
      draw={useCallback(
        (g: PixiGraphics) => {
          g.clear();
          if (dim > 0) {
            const size = mapPixelSize(columns, rows, topology);
            g.beginFill(DIM_COLOR, dim);
            g.drawRect(0, 0, size.width, size.height);
            g.endFill();
          }
          drawAreas(g, areas, topology);
          drawBands(g, bands, topology);
          drawBoxes(g, boxes, topology);
        },
        [dim, areas, bands, boxes, columns, rows, topology],
      )}
    />
  );
};

/** 部隊の上に重ねる印。矢印、動いた先の部隊、番号、HP の変化 */
export const AdvisorOverlay = ({ overlay }: LayerProps) => {
  const topology = useCameraStore((state) => state.map.topology);
  const { arrows, ghosts, badges, labels } = overlay;

  return (
    <Container>
      {ghosts.map(({ sprite, cell, bubble }) => {
        const corner = cellCorner(cell, topology);
        const image = `/assets/units/${sprite.faction}/${UNIT_IMAGE_MAP[sprite.unitType] ?? "infantry"}.png`;
        const key = `${sprite.unitType}-${cell.x}-${cell.y}`;
        if (!bubble) {
          return (
            <Sprite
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
          <Container key={key} x={corner.x + 3} y={corner.y + TILE_SIZE + 5}>
            <Graphics
              draw={(g) => {
                g.clear();
                g.lineStyle(3, TONE_COLOR.own, 1);
                g.beginFill(0x1d2126, 1);
                g.drawRoundedRect(0, 0, TILE_SIZE - 6, BUBBLE_SIZE, 8);
                g.endFill();
                g.lineStyle(0);
                g.beginFill(TONE_COLOR.own, 1);
                g.drawPolygon([15, 0, 21, -7, 27, 0]);
                g.endFill();
              }}
            />
            <Sprite image={image} x={4} y={1} width={BUBBLE_SIZE - 2} height={BUBBLE_SIZE - 2} />
          </Container>
        );
      })}
      <Graphics
        draw={useCallback(
          (g: PixiGraphics) => {
            g.clear();
            drawArrows(g, arrows, topology);
          },
          [arrows, topology],
        )}
      />
      <Graphics
        draw={useCallback(
          (g: PixiGraphics) => {
            g.clear();
            drawBadges(g, badges, topology);
          },
          [badges, topology],
        )}
      />
      {badges.map(({ cell, text, shape, tone }) => {
        const center = badgeCenter(cell, shape, topology);
        return (
          <Text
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
          <Container
            key={`${cell.x}-${cell.y}-${place}-${text}`}
            x={center.x}
            y={center.y + (place === "above" ? -offset : offset)}
          >
            {/* ほかの印と重なっても読めるように、下地を敷く */}
            <Graphics
              draw={(g) => {
                const { width, height } = TextMetrics.measureText(text, style);
                g.clear();
                g.beginFill(DIM_COLOR, 0.8);
                g.drawRoundedRect(-width / 2 - 4, -height / 2, width + 8, height, 6);
                g.endFill();
              }}
            />
            <Text text={text} style={style} anchor={0.5} resolution={TEXT_RESOLUTION} />
          </Container>
        );
      })}
    </Container>
  );
};
