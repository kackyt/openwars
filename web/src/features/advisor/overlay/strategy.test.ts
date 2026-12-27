import { describe, expect, it } from "vitest";
import { FACTION_GREEN } from "../../../constants/mappings";
import { islandMap, type Scene, threatenedBy } from "../testing/fixtures";
import type { CaptureTarget, Planned, Strategy } from "../types";
import { type BoardView, overlayCells } from "./model";
import { ALL_LAYERS, strategyOverlay } from "./strategy";

const boardOf = (scene: Scene): BoardView => ({
  units: scene.units,
  properties: scene.properties,
  faction: "green",
});
const planOf = <T>(planned: Planned<T>): T => {
  if (planned.status !== "planned") throw new Error("計画がない");
  return planned.value;
};

const { strategy } = islandMap;
const board = boardOf(islandMap);
const captures = planOf(strategy.captures);
const first = threatenedBy(islandMap, 3);
const draw = (
  shown: Parameters<typeof strategyOverlay>[1] = null,
  layers = ALL_LAYERS,
  plan: Strategy = strategy,
) => strategyOverlay(plan, shown, layers, board);

describe("strategyOverlay", () => {
  it("選んだ地域はエンジンから届いた範囲だけを示す", () => {
    const at = { x: 4, y: 3 };
    const cells = [at, { x: 7, y: 4 }];
    const overlay = draw({ kind: "region", at }, ALL_LAYERS, {
      ...strategy,
      regions: [{ at, cells, own: 1000, enemy: 500, featured: true }],
    });
    expect(overlay.boxes.map(({ cell }) => cell)).toEqual(cells);
    expect(overlay.arrows).toEqual([]);
  });
  it("取る拠点に、金の枠と優先順の番号を付ける", () => {
    const { badges, boxes } = draw();
    captures.forEach(({ at }, i) => {
      expect(badges).toContainEqual({
        cell: at,
        text: String(i + 1),
        shape: "circle",
        tone: "gold",
      });
      expect(boxes).toContainEqual(expect.objectContaining({ cell: at, tone: "gold" }));
    });
  });

  it("守る拠点に、盾と、敵の占領完了までの手番数を付ける", () => {
    const plan: Strategy = { ...strategy, defenses: { status: "planned", value: [first] } };
    const overlay = draw(null, ALL_LAYERS, plan);
    expect(overlay.badges).toContainEqual({
      cell: first.at,
      text: "3",
      shape: "shield",
      tone: "shield",
    });
    expect(overlay.boxes).toContainEqual(
      expect.objectContaining({ cell: first.at, tone: "shield", dashed: true }),
    );
  });

  it("今回作る部隊を、施設からの吹き出しにする", () => {
    const { now } = planOf(strategy.production);
    expect(draw().ghosts.filter(({ bubble }) => bubble)).toHaveLength(now.length);
  });

  it("首都へ進む向きを、自軍の首都からの帯で示す", () => {
    const home = islandMap.properties.find(
      ({ type, owner }) => type === "capital" && owner === FACTION_GREEN,
    );
    const { capital } = planOf(strategy.victory);
    expect(draw().bands).toEqual([{ from: { x: home?.x, y: home?.y }, to: capital }]);
  });

  it("最初は、部隊からの線を出さない", () => {
    expect(draw().arrows).toEqual([]);
  });

  it("取る拠点に触れると、担当部隊からの線を足す", () => {
    const [target] = captures;
    const [walker, arrived] = islandMap.units.filter(({ faction }) => faction === "green");
    const unitOf = ({ id, type, x, y }: typeof walker) => ({
      unit: id,
      unit_type: type,
      at: { x, y },
      role: "占領",
    });
    // もう拠点の上にいる部隊には、線を引かない
    const at = { x: arrived.x, y: arrived.y };
    const aimed = { ...target, at, units: [unitOf(walker), unitOf(arrived)] };
    const plan: Strategy = { ...strategy, captures: { status: "planned", value: [aimed] } };
    const { arrows, boxes } = draw({ kind: "capture", at }, ALL_LAYERS, plan);
    expect(arrows.map(({ from, to }) => [from, to])).toEqual([[{ x: walker.x, y: walker.y }, at]]);
    expect(boxes).toContainEqual(expect.objectContaining({ cell: at, strong: true }));
  });

  it("守る拠点に触れると、いちばん早く占領を終える敵からの線を足す", () => {
    const enemy = islandMap.units.find(({ faction }) => faction === "blue");
    if (!enemy) throw new Error("敵がいない");
    const plan: Strategy = {
      ...strategy,
      defenses: {
        status: "planned",
        value: [{ ...first, enemy: { turns: 2, unit: enemy.id } }],
      },
    };
    const { arrows } = draw({ kind: "defense", at: first.at }, ALL_LAYERS, plan);
    expect(arrows).toEqual([
      expect.objectContaining({ from: { x: enemy.x, y: enemy.y }, to: first.at, tone: "danger" }),
    ]);
  });

  it("盤面から消えた部隊の線は描かない", () => {
    const target = captures.find(({ units }) => units.length > 0) as CaptureTarget;
    const overlay = strategyOverlay(strategy, { kind: "capture", at: target.at }, ALL_LAYERS, {
      ...board,
      units: [],
    });
    expect(overlay.arrows).toEqual([]);
  });

  it("表示を消した種類だけが消える", () => {
    const all = draw();
    const count = (overlay: typeof all, tone: string) =>
      overlay.badges.filter((badge) => badge.tone === tone).length;
    const noTake = draw(null, { ...ALL_LAYERS, take: false });
    expect(count(noTake, "gold")).toBe(0);
    expect(count(noTake, "shield")).toBe(count(all, "shield"));
    expect(count(draw(null, { ...ALL_LAYERS, hold: false }), "shield")).toBe(0);
    expect(draw(null, { ...ALL_LAYERS, make: false }).ghosts).toEqual([]);
    expect(draw(null, { ...ALL_LAYERS, advance: false }).bands).toEqual([]);
  });

  it("計画がなくても描ける", () => {
    const none = { status: "none", note: "計画なし" } as const;
    const empty: Strategy = {
      ...strategy,
      victory: none,
      operations: none,
      captures: none,
      defenses: none,
      production: none,
    };
    const overlay = draw(null, ALL_LAYERS, empty);
    expect(overlayCells(overlay)).toEqual([]);
    expect(overlay.bands).toEqual([]);
  });
});
