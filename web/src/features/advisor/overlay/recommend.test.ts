import { describe, expect, it } from "vitest";
import { islandMap, type Scene, smallMap } from "../testing/fixtures";
import type { Candidate, CombatFacts, HpChange, MoveFacts } from "../types";
import { type BoardView, EMPTY_OVERLAY, hpText, mergeOverlays, overlayCells } from "./model";
import { moveOverlay, recommendOverlay } from "./recommend";

const boardOf = (scene: Scene): BoardView => ({
  units: scene.units,
  properties: scene.properties,
  faction: "green",
});
const board = boardOf(smallMap);

const unitAt = (id: string) => {
  const unit = smallMap.units.find((u) => u.id === id);
  if (!unit) throw new Error(`部隊がない: ${id}`);
  return { x: unit.x, y: unit.y };
};

type AttackCandidate = Candidate & { move: { kind: "attack" } };
const attacks = smallMap.candidates.filter((c): c is AttackCandidate => c.move.kind === "attack");
const stays = ({ move }: AttackCandidate) => {
  const from = unitAt(move.unit);
  return from.x === move.to.x && from.y === move.to.y;
};
/** 動かずに撃つ、反撃を受けない手 */
const shot = attacks.find(stays) as AttackCandidate;
/** 動いてから攻撃し、反撃を受ける手。この場面の相手は反撃できないので、その事実だけを置き換える */
const charge = ((found) => ({
  ...found,
  facts: {
    ...found.facts,
    combat: { ...found.facts.combat, counter: "received" } as CombatFacts,
  },
}))(attacks.find((c) => !stays(c)) as AttackCandidate);

const change = (before: number, min: number, max: number): HpChange => {
  const value = (display: number) => ({ raw: display * 10, display });
  return {
    before: value(before),
    after_min: value(min),
    after_expected: value(min),
    after_max: value(max),
  };
};

describe("hpText", () => {
  it("乱数で変わる幅を、画面と同じ 10 段階で示す", () => {
    expect(hpText(change(10, 4, 5))).toEqual({ before: 10, min: 4, max: 5, text: "10 → 4〜5" });
  });
  it("幅がなければ、1 つの数にする", () => {
    expect(hpText(change(8, 0, 0)).text).toBe("8 → 0");
  });
});

describe("moveOverlay", () => {
  it("攻撃は、移動と攻撃の矢印、標的の枠、敵と自軍の HP を出す", () => {
    const { move, facts } = charge;
    const overlay = moveOverlay(move, facts, board);
    const target = unitAt(move.target);
    expect(overlay.arrows).toEqual([
      { from: unitAt(move.unit), to: move.to, tone: "plain", head: true },
      { from: move.to, to: target, tone: "danger", head: true },
    ]);
    expect(overlay.boxes).toContainEqual({ cell: target, tone: "danger", strong: true });
    const { enemy, own } = facts.combat ?? {};
    expect(overlay.labels).toEqual([
      { cell: target, text: hpText(enemy as HpChange).text, tone: "enemy", place: "above" },
      { cell: move.to, text: hpText(own as HpChange).text, tone: "own", place: "below" },
    ]);
    expect(overlay.ghosts).toHaveLength(1);
    expect(overlay.litUnits).toEqual([move.unit, move.target]);
  });

  it("動かずに撃つ手では、移動の矢印と、動いた先の部隊を出さない", () => {
    const overlay = moveOverlay(shot.move, shot.facts, board);
    expect(overlay.arrows).toHaveLength(1);
    expect(overlay.arrows[0].tone).toBe("danger");
    expect(overlay.ghosts).toEqual([]);
  });

  it("反撃を受けない攻撃では、自軍の HP を出さない", () => {
    const overlay = moveOverlay(shot.move, shot.facts, board);
    expect(overlay.labels.map(({ tone }) => tone)).toEqual(["enemy"]);
  });

  it("占領は、拠点を金の枠で囲み、耐久の変化を出す", () => {
    const capture = islandMap.candidates.find(({ move }) => move.kind === "capture") as Candidate;
    const overlay = moveOverlay(capture.move, capture.facts, boardOf(islandMap));
    const { points_before, points_after } = capture.facts.capture ?? {};
    expect(overlay.boxes.some(({ tone }) => tone === "gold")).toBe(true);
    expect(overlay.labels[0]).toMatchObject({
      text: `耐久 ${points_before} → ${points_after}`,
      tone: "gold",
    });
  });

  it("生産は、施設からの吹き出しを出す", () => {
    const { x, y } = smallMap.properties[0];
    const overlay = moveOverlay(
      { kind: "produce", site: { x, y }, unit_type: "infantry" },
      null,
      board,
    );
    expect(overlay.ghosts).toEqual([
      { sprite: { unitType: "infantry", faction: "green" }, cell: { x, y }, bubble: true },
    ]);
  });

  it("降車は、運ぶ部隊の移動と、降ろすマスを出す", () => {
    const [carrier, cargo] = smallMap.units;
    const overlay = moveOverlay(
      {
        kind: "drop",
        unit: carrier.id,
        to: { x: 0, y: 1 },
        cargo: cargo.id,
        drop_to: { x: 0, y: 2 },
      },
      null,
      board,
    );
    expect(overlay.arrows[overlay.arrows.length - 1]).toMatchObject({
      from: { x: 0, y: 1 },
      to: { x: 0, y: 2 },
    });
    expect(overlay.ghosts[overlay.ghosts.length - 1]).toMatchObject({
      sprite: { unitType: cargo.type },
      cell: { x: 0, y: 2 },
    });
  });

  it("手番終了と、盤面にいない部隊の手では、何も出さない", () => {
    expect(moveOverlay({ kind: "end_turn" }, null, board)).toEqual(EMPTY_OVERLAY);
    expect(moveOverlay({ kind: "wait", unit: "いない", to: { x: 1, y: 1 } }, null, board)).toEqual(
      EMPTY_OVERLAY,
    );
  });

  it("すべての場面の候補を、例外なく描ける", () => {
    for (const scene of [smallMap, islandMap]) {
      for (const { move, facts } of scene.candidates) moveOverlay(move, facts, boardOf(scene));
    }
  });
});

describe("recommendOverlay", () => {
  const facts = (c: Candidate): MoveFacts => c.facts;
  const recommend = (shown = smallMap.candidates[0]) =>
    recommendOverlay(smallMap.candidates, { move: shown.move, facts: facts(shown) }, board);

  it("選んだ手を実線で、ほかの候補を点線と番号で示し、関係のない部隊を暗くする", () => {
    const [first, ...others] = smallMap.candidates;
    const overlay = recommend(first);
    const actors = smallMap.candidates.flatMap(({ move }) => ("unit" in move ? [move.unit] : []));
    expect(overlay.dim).toBeGreaterThan(0);
    for (const id of actors) expect(overlay.litUnits).toContain(id);
    expect(overlay.litUnits?.length).toBeLessThan(smallMap.units.length);

    const moving = others.filter(({ move }) => {
      if (!("unit" in move)) return false;
      const from = unitAt(move.unit);
      return from.x !== move.to.x || from.y !== move.to.y;
    });
    expect(overlay.arrows.filter(({ dotted }) => dotted)).toHaveLength(moving.length);
  });

  it("同じ部隊の候補の番号は、1 つの印にまとめる", () => {
    const { badges } = recommend();
    const cells = badges.map(({ cell }) => `${cell.x},${cell.y}`);
    expect(new Set(cells).size).toBe(cells.length);
    const numbers = badges.flatMap(({ text }) => text.split("・")).sort();
    expect(numbers).toEqual(["1", "2", "3", "4", "5"]);
  });

  it("候補がなければ、何も出さない", () => {
    expect(recommendOverlay([], null, board)).toEqual(EMPTY_OVERLAY);
  });
});

describe("重ね合わせ", () => {
  it("両方の印を残し、明るくする部隊は合わせ、暗さは濃いほうにする", () => {
    const a = moveOverlay(charge.move, charge.facts, board);
    const b = { ...moveOverlay(shot.move, shot.facts, board), dim: 0.4 };
    const merged = mergeOverlays(a, b);
    expect(merged.arrows).toHaveLength(a.arrows.length + b.arrows.length);
    expect(merged.litUnits).toEqual(
      expect.arrayContaining([...(a.litUnits ?? []), ...(b.litUnits ?? [])]),
    );
    expect(merged.dim).toBe(0.4);
  });

  it("返答が、欄と同じ手を指しても、同じ印を二重に描かない", () => {
    const overlay = moveOverlay(charge.move, charge.facts, board);
    const badge = { cell: { x: 1, y: 1 }, text: "1", shape: "circle", tone: "plain" } as const;
    const marked = { ...overlay, badges: [badge] };
    expect(mergeOverlays(marked, marked)).toEqual(marked);
  });

  it("片方が全部隊を明るくするなら、部隊を暗くしない", () => {
    expect(mergeOverlays(EMPTY_OVERLAY, { ...EMPTY_OVERLAY, litUnits: ["1"] }).litUnits).toBeNull();
  });

  it("見る範囲は、矢印、枠、印のあるマスから求める", () => {
    const { move, facts } = charge;
    const cells = overlayCells(moveOverlay(move, facts, board));
    expect(cells).toContainEqual(unitAt(move.unit));
    expect(cells).toContainEqual(unitAt(move.target));
    expect(overlayCells(EMPTY_OVERLAY)).toEqual([]);
  });
});
