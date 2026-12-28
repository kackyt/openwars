import { act, fireEvent, screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import { useGameStore } from "../../../../store/gameStore";
import { startAdvisorSync, useAdvisorStore } from "../../store/advisorStore";
import { smallMap, threatenedBy } from "../../testing/fixtures";
import { type FakeEngine, resetAdvisor, settle, showScene } from "../../testing/game";
import { show } from "../../testing/render";
import type { AttackPlan, BoardAnalysis, ProductionPlan, Strategy } from "../../types";
import { StrategyTab } from ".";
import { sidesOf } from "./RatioBar";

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
  const open = async (strategy: Strategy = real, analysis: BoardAnalysis = smallMap.analysis) => {
    engine.advisorAnalyze.mockResolvedValue({ analysis });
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
    expect(within(row).getByRole("img", { name: "自軍 68 : 敵軍 32" })).toBeInTheDocument();
    fireEvent.click(row);
    expect(advisor().pinned).toEqual({ kind: "region", at });
    fireEvent.click(screen.getByRole("button", { name: /全地域/ }));
    expect(screen.getByRole("button", { name: /\(8,9\) 周辺/ })).toHaveTextContent("部隊なし");
  });

  /** バーの、片方の軍の塗り */
  const fill = (scope: HTMLElement, side: "own" | "enemy") => {
    const found = scope.querySelector<HTMLElement>(`[data-side="${side}"]`);
    if (!found) throw new Error(`${side} の塗りがない`);
    return found;
  };
  const showScore = (total_score: number) =>
    act(() =>
      useAdvisorStore.setState({
        analysis: {
          ...advisor().analysis,
          value: {
            ...smallMap.analysis,
            v4_score: { ...smallMap.analysis.v4_score, total_score },
          },
        },
      }),
    );

  it("形勢判断と地域別の戦力比を、続けて一番上に出す", async () => {
    const at = { x: 3, y: 7 };
    await open({ ...real, regions: [{ at, cells: [at], own: 1, enemy: 1, featured: true }] });
    const titles = screen.getAllByRole("heading").map((heading) => heading.textContent);
    expect(titles.slice(0, 3)).toEqual(["形勢判断", "地域別の戦力比", "攻める場所"]);
  });

  it("総合評価は、優勢な側の段だけを点灯し、点数は出さない", async () => {
    await open();
    for (const [score, verdict] of [
      [90814, "自軍優勢"],
      [-104367, "敵軍優勢"],
      [0, "互角"],
    ] as const) {
      showScore(score);
      const scale = screen.getByRole("img", { name: `総合評価: ${verdict}` });
      expect(scale.querySelector('[data-active="true"]')).toHaveTextContent(verdict);
      expect(scale.querySelectorAll('[data-active="true"]')).toHaveLength(1);
    }
    expect(text()).not.toMatch(/90,814|104,367/);
  });

  it("戦力は、両軍の塗りの長さと合計 100 の値で比べる", async () => {
    await open();
    const own = { ...smallMap.analysis.own, army_value: 45000 };
    const enemy = { ...smallMap.analysis.enemy, army_value: 55000 };
    act(() =>
      useAdvisorStore.setState({
        analysis: { ...advisor().analysis, value: { ...smallMap.analysis, own, enemy } },
      }),
    );
    const table = screen.getByRole("table", { name: "形勢" });
    const power = within(table).getByRole("row", { name: /戦力比/ });
    expect(power).toHaveTextContent("45,000G");
    expect(power).toHaveTextContent("55,000G");
    expect(within(power).getByRole("img", { name: "自軍 45 : 敵軍 55" })).toBeInTheDocument();
    expect(fill(power, "own").style.width).toBe("45%");
    expect(fill(power, "enemy").style.width).toBe("55%");
  });

  it("塗りの色は、盤面の陣営の色に合わせる", async () => {
    await open();
    const table = screen.getByRole("table", { name: "形勢" });
    const power = within(table).getByRole("row", { name: /戦力比/ });
    const [own, enemy] = [fill(power, "own"), fill(power, "enemy")];
    expect(own.dataset.faction).toBe("green");
    expect(enemy.dataset.faction).toBe("blue");
    // 青軍でプレイするときは入れ替わる
    expect(sidesOf("blue")).toEqual({ own: "blue", enemy: "green" });
  });

  it("両軍の収入、拠点、戦力を並べる", async () => {
    await open();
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

  it("取りたい拠点は、重要な順に番号を付け、取ると何が有利になるかを書く", async () => {
    await open();
    const { captures } = real;
    if (captures.status !== "planned") throw new Error();
    const rows = rowsOf("取りたい拠点");
    expect(rows).toHaveLength(captures.value.length);
    captures.value.forEach(({ at, reasons }, i) => {
      expect(rows[i]).toHaveTextContent(new RegExp(`^${i + 1}.*\\(${at.x},${at.y}\\)`));
      for (const reason of reasons) expect(rows[i]).toHaveTextContent(reason);
    });
  });

  const at = { x: 3, y: 5 };
  const strikeAt = (over: Partial<AttackPlan> = {}): Strategy => ({
    ...real,
    attack: {
      status: "strike",
      value: {
        at,
        landmark: { at: { x: 3, y: 6 }, terrain: "工場" },
        radius: 3,
        strikes: [
          { unit: "1", unit_type: "infantry", to: { x: 3, y: 7 }, target: "9" },
          { unit: "2", unit_type: "rockets", to: { x: 2, y: 8 }, target: "9" },
          { unit: "3", unit_type: "infantry", to: { x: 4, y: 6 }, target: "8" },
        ],
        targets: [
          { unit: "9", unit_type: "recon", at, defeated: true },
          { unit: "8", unit_type: "infantry", at: { x: 4, y: 5 }, defeated: false },
        ],
        dealt: 5000,
        received: 1200,
        own: 9000,
        enemy: 6000,
        prize: {
          at: { x: 3, y: 6 },
          terrain: "工場",
          reason: "敵の生産施設 5→4",
        },
        ...over,
      },
    },
  });

  it("攻める場所は、選ばなくても、場所と攻撃する部隊と狙う敵を 1 か所だけ答える", async () => {
    await open(strikeAt());
    expect(screen.getByRole("heading", { name: "攻める場所" })).toBeInTheDocument();
    expect(text()).toContain("工場 (3,6) の周り");
    expect(rowsOf("攻撃する部隊").map((row) => row.textContent)).toEqual([
      "軽歩兵 ×2",
      "ロケットランチャー ×1",
    ]);
    expect(rowsOf("狙う敵")).toHaveLength(2);
    expect(text()).toContain("与える損害最大 5,000G（1 部隊を撃破）");
    expect(text()).toContain("反撃の損害約 1,200G");
    expect(text()).toContain("次の狙い工場 (3,6)敵の生産施設 5→4");
    expect(screen.getByRole("img", { name: "自軍 60 : 敵軍 40" })).toBeInTheDocument();
    expect(text()).not.toContain("割に合わない");
    expect(advisor().pinned).toBeNull();
  });

  it("反撃の損害の方が大きければ、割に合わないと書く", async () => {
    await open(strikeAt({ received: 6000 }));
    expect(text()).toContain("反撃の損害約 6,000G（割に合わない）");
    resetAdvisor();
    engine = showScene(smallMap);
    await open(strikeAt({ received: 0 }));
    expect(text()).toContain("反撃の損害なし");
  });

  it("収入の増減や勝ち負けのように、ルールから分かることは書かない", async () => {
    // 首都やただの都市のように、書くことがない拠点もある
    await open(strikeAt({ prize: { at: { x: 1, y: 1 }, terrain: "都市", reason: null } }));
    expect(text()).toContain("次の狙い都市 (1,1)");
    expect(text()).not.toMatch(/収入が|勝ちになり|負けになり|先に倒す必要/);
  });

  it("攻撃が届く敵がいなければ次に向かう拠点を、動ける部隊がなければそのことを書く", async () => {
    const value = { at, terrain: "空港", reason: "航空機を作れるようになる" };
    await open({ ...real, attack: { status: "advance", value } });
    expect(text()).toContain("攻撃が届く敵はいません。");
    expect(text()).toContain("空港 (3,5) へ進む");
    expect(text()).toContain("航空機を作れるようになる");
    resetAdvisor();
    engine = showScene(smallMap);
    await open({ ...real, attack: { status: "advance", value: null } });
    expect(text()).toContain("攻撃が届く敵はいません。");
    expect(text()).not.toContain("へ進む");
    resetAdvisor();
    engine = showScene(smallMap);
    await open({ ...real, attack: { status: "done" } });
    expect(text()).toContain("動ける部隊はもういません。");
  });

  it("首都を占領するか全滅させるかの話はしない", async () => {
    await open();
    expect(text()).not.toMatch(/勝ち方|目指しましょう|全滅/);
  });

  it("敵が乗っている拠点には、先に倒す敵を書く", async () => {
    const { captures } = real;
    if (captures.status !== "planned") throw new Error();
    const [target] = captures.value;
    const held = { ...target, held_by: { unit: smallMap.units[0].id, unit_type: "rockets" } };
    const free = { ...target, at: { x: 0, y: 0 }, held_by: null };
    await open({ ...real, captures: { status: "planned", value: [held, free] } });
    const rows = rowsOf("取りたい拠点");
    expect(rows[0]).toHaveTextContent("敵のロケットランチャーがいる");
    expect(rows[1]).not.toHaveTextContent("先に倒す");
  });

  it("守りたい拠点は、取られると何が不利になるかと、向かってくる敵の数を書く", async () => {
    const target = threatenedBy(smallMap, 3);
    await open({ ...real, defenses: { status: "planned", value: [target] } });
    const [row] = rowsOf("守りたい拠点");
    for (const reason of target.reasons) expect(row).toHaveTextContent(reason);
    expect(row).toHaveTextContent("約 3 手番");
    expect(row).toHaveTextContent("敵の歩兵 2 部隊が接近中");
  });

  it("取る所も守る所もなければ、そう書く", async () => {
    await open({
      ...real,
      captures: none,
      defenses: none,
    });
    expect(screen.getByText("すぐに取りに行ける拠点はありません。")).toBeInTheDocument();
    expect(screen.getByText("敵に取られそうな拠点はありません。")).toBeInTheDocument();
  });

  /** 「作るとよい部隊」の表の、本体の行 */
  const orderRows = () =>
    within(screen.getByRole("table", { name: "作るとよい部隊" }))
      .getAllByRole("row")
      .slice(1);
  const [first] = production.now;
  const bought = (aim: string, targets: string[] = [], x = 6) => ({
    ...first,
    move: { kind: "produce" as const, site: { x, y: 5 }, unit_type: "infantry" },
    purpose: { operation: "占領", slot: "戦闘", aim, targets, anchor: { x: 1, y: 1 } },
  });
  const openWith = (now: ProductionPlan["now"]) =>
    open({ ...real, production: { status: "planned", value: { ...production, now } } });

  it("作るとよい部隊は、部隊・費用・買う目的の表にし、施設の場所は出さない", async () => {
    await open({ ...real, production: { status: "planned", value: production } });
    const table = screen.getByRole("table", { name: "作るとよい部隊" });
    expect(
      within(table)
        .getAllByRole("columnheader")
        .map((head) => head.textContent),
    ).toEqual(["部隊", "費用", "買う目的"]);
    const rows = orderRows();
    expect(rows.map((row) => row.textContent)).toEqual([
      expect.stringContaining("軽歩兵 ×2"),
      expect.stringContaining("輸送ヘリ ×1"),
    ]);
    expect(rows[0]).toHaveTextContent("2,000G");
    expect(table.textContent).not.toMatch(/施設|\(6,5\)/);
    expect(text()).not.toContain("残る資金");
    expect(text()).toContain("1,000G は、次の手番のために残しましょう。");
    expect(screen.getByRole("heading", { name: "この手番に作るとよい部隊" })).toBeInTheDocument();
    expect(text()).toContain("部隊を動かすと変わります");
  });

  it("ためる資金は、何を買うためかを 1 文で言う", async () => {
    const saving = { amount: 3985, unit_types: ["fighter"] };
    await open({ ...real, production: { status: "planned", value: { ...production, saving } } });
    expect(text()).toContain("軽戦闘機を買うために、3,985G は使わずに残しましょう。");
    expect(text()).not.toMatch(/残る資金|うち/);
  });

  it("作る部隊がなく資金をためるときは、1 文だけにする", async () => {
    const value = { ...production, now: [], saving: { amount: 3985, unit_types: ["fighter"] } };
    await open({ ...real, production: { status: "planned", value } });
    expect(text()).toContain("この手番は作らず、軽戦闘機を買う資金をためましょう。");
    expect(text()).not.toMatch(/3,985G|資金をためるのがおすすめ/);
  });

  it("次の手番以降の目安は、手番ごとに 1 行へまとめる", async () => {
    const later = (turns_ahead: number, unit_type: string, cost: number) => ({
      turns_ahead,
      site: { x: 1, y: 1 },
      unit_type,
      label: "",
      cost,
      operation: "占領",
      anchor: { x: 1, y: 1 },
    });
    await open({
      ...real,
      production: {
        status: "planned",
        value: {
          ...production,
          later: {
            status: "planned",
            value: [
              later(1, "infantry", 1000),
              later(1, "recon", 4200),
              later(1, "infantry", 1000),
              later(2, "recon", 4200),
            ],
          },
        },
      },
    });
    const table = screen.getByRole("table", { name: "次の手番以降の目安" });
    const [, first, second] = within(table).getAllByRole("row");
    expect(first).toHaveTextContent("1 手番後軽歩兵 ×2、装甲車 ×16,200G");
    expect(second).toHaveTextContent("2 手番後装甲車 ×14,200G");
  });

  it("同じ兵種でも目的が違えば行を分け、狙う敵を添える", async () => {
    await openWith([
      bought("拠点を占領する"),
      bought("拠点を占領する", [], 5),
      bought("占領の邪魔になる敵を倒す", ["recon", "infantry"]),
      bought("占領の邪魔になる敵を倒す", ["infantry", "artillery"], 5),
    ]);
    const rows = orderRows();
    expect(rows).toHaveLength(2);
    expect(rows[0]).toHaveTextContent("軽歩兵 ×2");
    expect(rows[0]).toHaveTextContent("拠点を占領する");
    expect(rows[0]).not.toHaveTextContent("狙う敵");
    expect(rows[1]).toHaveTextContent("占領の邪魔になる敵を倒す");
    expect(rows[1]).toHaveTextContent("狙う敵: 装甲車、軽歩兵、砲台");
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

  it("欄ごとに、見出しの隣のスイッチでマップの印を消せる", async () => {
    await open({
      ...strikeAt(),
      defenses: { status: "planned", value: [threatenedBy(smallMap, 3)] },
      production: { status: "planned", value: production },
    });
    const sections = [
      "攻める場所",
      "危ない部隊",
      "取りたい拠点",
      "守りたい拠点",
      "この手番に作るとよい部隊",
    ];
    for (const name of sections) {
      const section = screen.getByRole("heading", { name }).closest("section");
      if (!section) throw new Error(`欄がない: ${name}`);
      const toggle = within(section).getByRole("switch", { name: `${name}をマップに表示` });
      expect(toggle).toBeChecked();
    }
    const take = screen.getByRole("switch", { name: "取りたい拠点をマップに表示" });
    fireEvent.click(take);
    expect(take).not.toBeChecked();
    expect(advisor().strategyLayers).toEqual({
      attack: true,
      threat: true,
      take: false,
      hold: true,
      make: true,
    });
  });

  it("手を打っても欄を消さず、答えを待つ間は押せなくし、開いた一覧も閉じない", async () => {
    await open();
    const stop = startAdvisorSync();
    await act(settle);
    fireEvent.click(screen.getByRole("button", { name: /倒されにくい部隊も見る/ }));
    const list = screen.getByRole("list", { name: "危ない部隊" });
    const rows = rowsOf("危ない部隊").length;

    act(() => useGameStore.setState({ unitData: [...smallMap.units] }));
    expect(screen.queryByText("参謀が考えています…")).toBeNull();
    expect(list).toBeInTheDocument();
    expect(list.closest("[aria-busy]")).toHaveAttribute("aria-busy", "true");
    fireEvent.click(within(rowsOf("危ない部隊")[0]).getByRole("button"));
    expect(advisor().pinned).toBeNull();

    await act(settle);
    // 作り直さず、同じ部品のまま中身だけが新しくなる
    expect(screen.getByRole("list", { name: "危ない部隊" })).toBe(list);
    expect(rowsOf("危ない部隊")).toHaveLength(rows);
    expect(list.closest("[aria-busy]")).toHaveAttribute("aria-busy", "false");
    fireEvent.click(within(rowsOf("危ない部隊")[0]).getByRole("button"));
    expect(advisor().pinned).not.toBeNull();
    stop();
  });

  it("マップに出すものがない欄には、スイッチを置かない", async () => {
    await open(
      {
        ...real,
        attack: { status: "done" },
        captures: none,
        defenses: none,
        production: none,
      },
      { ...smallMap.analysis, unit_threats: [], threat_cells: [] },
    );
    expect(screen.queryAllByRole("switch")).toEqual([]);
  });

  describe("危ない部隊", () => {
    const { analysis } = smallMap;
    const lost = analysis.unit_threats.filter(({ predicted_loss }) => predicted_loss);
    const safe = analysis.unit_threats.filter(({ predicted_loss }) => !predicted_loss);
    const more = () => screen.getByRole("button", { name: /倒されにくい部隊も見る/ });

    it("倒されそうな部隊だけを並べ、倒されにくい部隊は開いたときだけ後ろに足す", async () => {
      await open();
      expect(rowsOf("危ない部隊")).toHaveLength(lost.length);
      expect(more()).toHaveTextContent(`（${safe.length}）`);
      fireEvent.click(more());
      expect(rowsOf("危ない部隊")).toHaveLength(lost.length + safe.length);
      fireEvent.click(screen.getByRole("button", { name: "倒されそうな部隊だけに戻す" }));
      expect(rowsOf("危ない部隊")).toHaveLength(lost.length);
    });

    it("行に、倒すのに必要な敵の数と、一番痛い 1 発の HP を出す", async () => {
      await open();
      const [row] = rowsOf("危ない部隊");
      expect(row).toHaveTextContent(`敵 ${lost[0].attackers_to_kill} 部隊で倒される`);
      expect(row).toHaveTextContent(`HP ${lost[0].hardest_hit.before.display} →`);
    });

    it("倒されそうな部隊がなければ、そう書く。全員でも倒せない部隊は、そのとおりに書く", async () => {
      const tough = { ...safe[0], attackers_to_kill: null };
      await open(real, { ...analysis, unit_threats: [tough] });
      expect(screen.getByText("倒されそうな部隊はありません。")).toBeInTheDocument();
      fireEvent.click(more());
      expect(rowsOf("危ない部隊")[0]).toHaveTextContent("残る見込み（乱数を除く）");
    });

    it("行を押すと部隊を選ぶ。選んだ部隊は、たたんでも残る", async () => {
      await open();
      fireEvent.click(more());
      fireEvent.click(within(rowsOf("危ない部隊")[lost.length]).getByRole("button"));
      expect(advisor().pinned).toEqual({ kind: "unit", id: safe[0].unit });
      fireEvent.click(screen.getByRole("button", { name: "倒されそうな部隊だけに戻す" }));
      expect(rowsOf("危ない部隊")).toHaveLength(lost.length + 1);
    });
  });
});
