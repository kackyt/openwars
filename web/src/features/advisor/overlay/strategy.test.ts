import { describe, expect, it } from "vitest";
import { FACTION_GREEN } from "../../../constants/mappings";
import { islandMap, type Scene, smallMap, threatenedBy } from "../testing/fixtures";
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
/** 攻める場所のほかの印だけを見る */
const QUIET: Strategy = { ...strategy, attack: { status: "done" } };
const captures = planOf(strategy.captures);
const first = threatenedBy(islandMap, 3);
const draw = (
  shown: Parameters<typeof strategyOverlay>[2] = null,
  layers = ALL_LAYERS,
  plan: Strategy = QUIET,
) => strategyOverlay(plan, null, shown, layers, board);

describe("strategyOverlay", () => {
  it("選んだ地域はエンジンから届いた範囲だけを示す", () => {
    const at = { x: 4, y: 3 };
    const cells = [at, { x: 7, y: 4 }];
    const overlay = draw({ kind: "region", at }, ALL_LAYERS, {
      ...QUIET,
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
    const plan: Strategy = { ...QUIET, defenses: { status: "planned", value: [first] } };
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

  it("攻める場所は、選ばなくても狙う敵を囲む。部隊からの矢印は出さない", () => {
    const [walker] = islandMap.units.filter(({ faction }) => faction === FACTION_GREEN);
    const enemy = islandMap.units.find(({ faction }) => faction !== FACTION_GREEN);
    if (!enemy) throw new Error("敵がいない");
    const at = { x: enemy.x, y: enemy.y };
    const plan: Strategy = {
      ...strategy,
      attack: {
        status: "strike",
        value: {
          at,
          landmark: null,
          radius: 3,
          strikes: [{ unit: walker.id, unit_type: walker.type, to: at, target: enemy.id }],
          targets: [{ unit: enemy.id, unit_type: enemy.type, at, defeated: false }],
          dealt: 1000,
          received: 0,
          own: 1000,
          enemy: 1000,
          prize: null,
        },
      },
    };
    const overlay = draw(null, ALL_LAYERS, plan);
    expect(overlay.arrows).toEqual([]);
    expect(overlay.boxes).toContainEqual(expect.objectContaining({ cell: at, tone: "danger" }));
    expect(overlay.badges).toContainEqual(expect.objectContaining({ cell: at, text: "攻" }));
    const hidden = draw(null, { ...ALL_LAYERS, attack: false }, plan);
    expect(hidden.badges).not.toContainEqual(expect.objectContaining({ text: "攻" }));
  });

  it("攻撃が届く敵がいなければ、次に向かう拠点に印を付ける", () => {
    const at = { x: 1, y: 2 };
    const value = { at, terrain: "都市", reason: null };
    const overlay = draw(null, ALL_LAYERS, {
      ...strategy,
      attack: { status: "advance", value },
    });
    expect(overlay.badges).toContainEqual(expect.objectContaining({ cell: at, text: "次" }));
    expect(overlay.boxes).toContainEqual(expect.objectContaining({ cell: at, tone: "danger" }));
    // 勧める拠点がなければ、印も出さない
    const nowhere: Strategy = { ...strategy, attack: { status: "advance", value: null } };
    expect(draw(null, ALL_LAYERS, nowhere)).toEqual(draw());
  });

  it("取る拠点と守る拠点からの線は、触れるまで出さない", () => {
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
    const plan: Strategy = { ...QUIET, captures: { status: "planned", value: [aimed] } };
    const { arrows, boxes } = draw({ kind: "capture", at }, ALL_LAYERS, plan);
    expect(arrows.map(({ from, to }) => [from, to])).toEqual([[{ x: walker.x, y: walker.y }, at]]);
    expect(boxes).toContainEqual(expect.objectContaining({ cell: at, strong: true }));
  });

  it("守る拠点に触れると、いちばん早く占領を終える敵からの線を足す", () => {
    const enemy = islandMap.units.find(({ faction }) => faction === "blue");
    if (!enemy) throw new Error("敵がいない");
    const plan: Strategy = {
      ...QUIET,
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
    const overlay = strategyOverlay(
      strategy,
      null,
      { kind: "capture", at: target.at },
      ALL_LAYERS,
      {
        ...board,
        units: [],
      },
    );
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
  });

  it("危ない部隊の印を、ほかの戦略の印と一緒に出し、スイッチで消せる", () => {
    const { analysis, strategy: plan } = smallMap;
    const show = (layers = ALL_LAYERS) =>
      strategyOverlay(plan, analysis, null, layers, boardOf(smallMap));
    const alerts = ({ badges }: ReturnType<typeof show>) =>
      badges.filter(({ shape }) => shape === "alert");
    expect(alerts(show()).length).toBeGreaterThan(0);
    expect(show().areas.length).toBeGreaterThan(0);
    expect(show().badges).toContainEqual(expect.objectContaining({ tone: "gold" }));

    const hidden = show({ ...ALL_LAYERS, threat: false });
    expect(alerts(hidden)).toEqual([]);
    expect(hidden.areas).toEqual([]);
    expect(hidden.badges).toContainEqual(expect.objectContaining({ tone: "gold" }));
  });

  it("危ない部隊を選ぶと、その部隊と狙ってくる敵のほかを暗くする", () => {
    const { analysis, strategy: plan } = smallMap;
    const [threat] = analysis.unit_threats;
    const target = { kind: "unit", id: threat.unit } as const;
    const overlay = strategyOverlay(plan, analysis, target, ALL_LAYERS, boardOf(smallMap));
    expect(overlay.litUnits).toEqual([threat.unit, ...threat.attackers]);
    expect(overlay.arrows).toHaveLength(threat.attackers.length);
  });

  it("計画がなくても描ける", () => {
    const none = { status: "none", note: "計画なし" } as const;
    const empty: Strategy = {
      ...QUIET,
      attack: { status: "done" },
      victory: none,
      operations: none,
      captures: none,
      defenses: none,
      production: none,
    };
    const overlay = draw(null, ALL_LAYERS, empty);
    expect(overlayCells(overlay)).toEqual([]);
  });
});
