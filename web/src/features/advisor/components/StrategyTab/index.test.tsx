import { fireEvent, screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import { useAdvisorStore } from "../../store/advisorStore";
import { smallMap } from "../../testing/fixtures";
import { type FakeEngine, resetAdvisor, settle, showScene } from "../../testing/game";
import { show } from "../../testing/render";
import type { ProductionPlan, Strategy } from "../../types";
import { StrategyTab } from ".";

const none = { status: "none", note: "計画なし" } as const;
const { strategy: real } = smallMap;

/** 同じ兵種を 2 か所で作り、目的の記録がない生産 */
const production: ProductionPlan = {
  basis: "estimate",
  now: [
    ["infantry", 6, 5, 1000],
    ["infantry", 5, 6, 1000],
    ["transporthelicopter", 5, 4, 4000],
  ].map(([unit_type, x, y, cost]) => ({
    move: {
      kind: "produce",
      site: { x: x as number, y: y as number },
      unit_type: String(unit_type),
    },
    label: `(${x},${y}) で生産`,
    cost: cost as number,
    purpose: null,
  })),
  later: none,
  saving: { amount: 1000, unit_types: [] },
  funds_left: 2000,
  unfilled: [
    { operation: "占領", anchor: { x: 5, y: 2 }, slot: "占領", amount: 1, reason: "作れません" },
  ],
};

describe("StrategyTab", () => {
  let engine: FakeEngine;
  const advisor = () => useAdvisorStore.getState();
  const open = async (strategy: Strategy = real) => {
    engine.advisorStrategy.mockResolvedValue({ strategy });
    advisor().setTab("strategy");
    advisor().setOpen(true);
    await settle();
    await show(<StrategyTab />);
  };
  const rowsOf = (name: string) =>
    within(screen.getByRole("list", { name })).getAllByRole("listitem");
  const text = () => document.body.textContent ?? "";

  beforeEach(() => {
    resetAdvisor();
    engine = showScene(smallMap);
  });

  it("地域の戦力比は合計100に丸め、部隊不在と互角を区別する", async () => {
    const at = { x: 3, y: 7 };
    const empty = { x: 8, y: 9 };
    await open({
      ...real,
      regions: [
        { at, cells: [at], own: 51154, enemy: 24490, featured: true },
        { at: empty, cells: [empty], own: 0, enemy: 0, featured: false },
      ],
    });
    const row = screen.getByRole("button", { name: /\(3,7\) 周辺/ });
    expect(row).toHaveTextContent("68 : 32");
    fireEvent.click(row);
    expect(advisor().pinned).toEqual({ kind: "region", at });
    fireEvent.click(screen.getByRole("button", { name: /全地域/ }));
    expect(screen.getByRole("button", { name: /\(8,9\) 周辺/ })).toHaveTextContent("部隊なし");
  });

  it("両軍の収入、拠点、戦力を並べる", async () => {
    await open();
    expect(screen.getByText(/全体評価/)).toBeInTheDocument();
    const table = screen.getByRole("table", { name: "形勢" });
    const { own, enemy } = smallMap.analysis;
    const income = within(table).getByRole("row", { name: /収入/ });
    expect(income).toHaveTextContent(`${own.income.toLocaleString("ja-JP")}G`);
    expect(income).toHaveTextContent(`${enemy.income.toLocaleString("ja-JP")}G`);
  });

  it("AI の内部の言葉を画面に出さない", async () => {
    await open({ ...real, production: { status: "planned", value: production } });
    expect(text()).not.toMatch(/V4|計画|作戦|任務|記録|不足|取り置き|担当|勝利予定|完了予定/);
  });

  it("取りたい拠点は、ほかに取れる拠点も同じ一覧に並べる", async () => {
    await open();
    const { captures, other_captures } = real;
    if (captures.status !== "planned") throw new Error();
    const all = captures.value.length + other_captures.length;
    const more = screen.queryByRole("button", { name: /か所も見る/ });
    if (more) fireEvent.click(more);
    expect(rowsOf("取りたい拠点")).toHaveLength(all);
  });

  it("取りたい拠点は、まず上位の 5 件だけを出し、残りは開いて見る", async () => {
    const { captures } = real;
    if (captures.status !== "planned") throw new Error();
    const many = Array.from({ length: 8 }, (_, i) => ({
      ...captures.value[0],
      at: { x: i, y: 0 },
    }));
    await open({ ...real, captures: { status: "planned", value: many }, other_captures: [] });
    expect(rowsOf("取りたい拠点")).toHaveLength(5);
    fireEvent.click(screen.getByRole("button", { name: "ほか 3 か所も見る" }));
    expect(rowsOf("取りたい拠点")).toHaveLength(8);
    fireEvent.click(screen.getByRole("button", { name: "上位だけにする" }));
    expect(rowsOf("取りたい拠点")).toHaveLength(5);
  });

  it("AI の事情の説明は、勝ち方に添えない", async () => {
    const { victory } = real;
    if (victory.status !== "planned") throw new Error();
    await open({
      ...real,
      victory: {
        status: "planned",
        value: { ...victory.value, blocked: "攻める日程が、まだ立っていません" },
      },
    });
    expect(text()).not.toContain("日程");
  });

  it("敵に取られそうな拠点は、守りたい拠点に入れ、早い順に並べる", async () => {
    await open({ ...real, defenses: none });
    expect(rowsOf("守りたい拠点")).toHaveLength(real.other_threats.length);
    const turns = rowsOf("守りたい拠点").map((row) =>
      Number(row.textContent?.match(/敵 約 (\d+) 手番/)?.[1] ?? Number.POSITIVE_INFINITY),
    );
    expect(turns).toEqual([...turns].sort((a, b) => a - b));
  });

  it("取る所も守る所もなければ、そう書く", async () => {
    await open({
      ...real,
      captures: none,
      other_captures: [],
      defenses: none,
      other_threats: [],
    });
    expect(screen.getByText("今は、すぐに取りに行ける拠点はありません。")).toBeInTheDocument();
    expect(screen.getByText("今のところ、敵に取られそうな拠点はありません。")).toBeInTheDocument();
  });

  it("作るとよい部隊は兵種ごとにまとめ、費用の合計と残る資金を出す", async () => {
    await open({ ...real, production: { status: "planned", value: production } });
    const rows = rowsOf("作るとよい部隊");
    expect(rows.map((row) => row.textContent)).toEqual([
      expect.stringContaining("軽歩兵 ×2"),
      expect.stringContaining("輸送ヘリ ×1"),
    ]);
    expect(rows[0]).toHaveTextContent("2,000G");
    expect(rows[0]).toHaveTextContent("(6,5)、(5,6)");
    expect(text()).toContain("残る資金 2,000G");
    expect(text()).toContain("うち 1,000G は、次の手番に残しておくのがおすすめです");
    expect(screen.getByRole("heading", { name: /部隊を動かすと変わります/ })).toBeInTheDocument();
  });

  it("作る目的の記録があれば添える", async () => {
    const [first] = production.now;
    await open({
      ...real,
      production: {
        status: "planned",
        value: {
          ...production,
          now: [
            {
              ...first,
              purpose: { operation: "占領", slot: "戦闘", anchor: { x: 1, y: 1 } },
            },
          ],
        },
      },
    });
    expect(rowsOf("作るとよい部隊")[0]).toHaveTextContent("占領のため");
  });

  it("行を押すと拠点を選び、触れると強調する", async () => {
    await open();
    const { captures } = real;
    if (captures.status !== "planned") throw new Error();
    const [row] = rowsOf("取りたい拠点").map((item) => within(item).getByRole("button"));
    const target = { kind: "capture", at: captures.value[0].at };
    fireEvent.mouseEnter(row);
    expect(advisor().hovered).toEqual(target);
    fireEvent.click(row);
    expect(advisor().pinned).toEqual(target);
  });

  it("マップに出す種類を切り替えられる", async () => {
    await open();
    fireEvent.click(screen.getByRole("button", { name: "取る", pressed: true }));
    expect(advisor().strategyLayers).toEqual({
      take: false,
      hold: true,
      make: true,
      advance: true,
    });
  });
});
