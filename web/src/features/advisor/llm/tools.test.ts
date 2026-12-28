import { beforeEach, describe, expect, it } from "vitest";
import { useGameStore } from "../../../store/gameStore";
import { islandMap, smallMap } from "../testing/fixtures";
import { type FakeEngine, resetAdvisor, showScene } from "../testing/game";
import { boardSnapshot, runTool, TOOLS } from "./tools";
import { strategyForLlm } from "./view";

describe("LLM に渡す tool", () => {
  let engine: FakeEngine;
  const calls = () =>
    Object.values(engine).reduce((sum, query) => sum + query.mock.calls.length, 0);
  const run = async (name: string, args = "{}") => {
    const outcome = await runTool(name, args);
    return { ...outcome, value: JSON.parse(outcome.content) };
  };

  beforeEach(() => {
    resetAdvisor();
    engine = showScene(smallMap);
  });

  it("盤面分析に、資金、作れる部隊、積み荷、燃料の少ない部隊を添える", async () => {
    const own = smallMap.units.filter(({ faction }) => faction === "green");
    const [carrier] = own;
    useGameStore.setState({
      unitData: smallMap.units.map((unit) =>
        unit.id === carrier.id
          ? {
              ...unit,
              fuel: { current: 10, max: 60 },
              is_loaded: true,
              cargo: [{ id: "900", type: "infantry" }],
            }
          : unit,
      ),
    });
    const { value } = await run("get_board_analysis");

    expect(value.funds).toBe(smallMap.turnInfo.funds);
    expect(value.turn).toBe(smallMap.turnInfo.turn);
    expect(value.production[0].units).toEqual([{ type: "infantry", name: "軽歩兵", cost: 1000 }]);
    expect(value.production[0].sites.length).toBeGreaterThan(0);
    const described = value.units.find((unit: { id: string }) => unit.id === carrier.id);
    expect(described).toMatchObject({
      type: carrier.type,
      fuel: "10/60",
      cargo: [{ id: "900", type: "infantry", name: "軽歩兵" }],
    });
  });

  it("兵種の性能と相性を、求められた分だけ調べる", async () => {
    const { value } = await run(
      "get_unit_info",
      JSON.stringify({ types: ["infantry"], against: ["tank"] }),
    );
    expect(engine.advisorUnits).toHaveBeenCalledWith({ types: ["infantry"], against: ["tank"] });
    expect(value.units[0].cost).toBe(1000);
  });

  it("調べる 5 つと、選択肢の表示だけで、手を実行するものがない", () => {
    expect(TOOLS.map(({ function: { name } }) => name)).toEqual([
      "get_board_analysis",
      "get_candidates",
      "compare_moves",
      "get_strategy",
      "get_unit_info",
      "offer_choices",
    ]);
    // Worker にある、盤面を変える関数の名前を使っていない
    expect(JSON.stringify(TOOLS)).not.toMatch(/submit|execute/i);
  });

  it("盤面分析は、マスごとの危険を除き、全部隊と全拠点の一覧を添える", async () => {
    const { value } = await run("get_board_analysis");
    expect(value).not.toHaveProperty("threat_cells");
    expect(value).not.toHaveProperty("v4_score");
    expect(value.predicted_losses).toBe(
      smallMap.analysis.unit_threats.filter((t) => t.predicted_loss).length,
    );
    expect(value.unit_threats).toEqual(smallMap.analysis.unit_threats);
    expect(value.units).toHaveLength(smallMap.units.length);
    expect(value.properties).toHaveLength(smallMap.properties.length);
    const [unit] = smallMap.units;
    expect(value.units[0]).toMatchObject({ id: unit.id, x: unit.x, y: unit.y, hp: unit.hp });
    expect(["own", "enemy"]).toContain(value.units[0].side);
  });

  it("退避手の札は tool と一括送信の両方で引け、おすすめの札も残る", async () => {
    const move_id = "101:999";
    const move = { kind: "wait", unit: "42", to: { x: 5, y: 9 } };
    const label = "軽歩兵 (5,7) → (5,9) 待機";
    const retreats = [{ move_id, move, label }];
    engine.advisorAnalyze.mockResolvedValue({
      analysis: { ...smallMap.analysis, retreats, new_losses_after_retreats: ["43"] },
    });
    const { value, moves } = await run("get_board_analysis");
    expect(value.retreats).toEqual(retreats);
    expect(value.new_losses_after_retreats).toEqual(["43"]);
    expect(moves[move_id]).toEqual({ move, label });
    const snapshot = await boardSnapshot();
    expect(snapshot?.content).toContain(label);
    expect(snapshot?.moves[move_id]).toEqual({ move, label });
    const first = smallMap.candidates[0];
    expect(snapshot?.moves[first.move_id]?.move).toEqual(first.move);
  });

  it("倒されそうな味方を狙える敵への攻撃だけを対応付ける", async () => {
    const analysis = smallMap.analysis;
    const [threat] = analysis.unit_threats;
    const [attack] = analysis.kills;
    if (attack.move.kind !== "attack") throw new Error("攻撃が必要です");
    const attackers = [attack.move.target];
    engine.advisorAnalyze.mockResolvedValue({
      analysis: {
        ...analysis,
        kills: [attack],
        unit_threats: [
          { ...threat, attackers, predicted_loss: true },
          { ...threat, unit: "other", attackers: [], predicted_loss: true },
          { ...threat, unit: "safe", attackers, predicted_loss: false },
        ],
      },
    });
    const { value } = await run("get_board_analysis");
    expect(value.predicted_losses).toBe(2);
    expect(value.attacks_on_threats).toEqual([{ ...attack, threatened: [threat.unit] }]);
  });

  it("LLM に渡す候補は、画面に並べる手だけにする", async () => {
    const [first, second, third] = smallMap.candidates;
    engine.advisorCandidates.mockResolvedValue({
      candidates: [
        { ...first, score: null },
        { ...second, score: 10 },
        { ...third, score: null },
      ],
    });
    const { value, moves } = await run("get_candidates");
    const ids = [first.move_id, second.move_id];
    expect(value.map(({ move_id }: { move_id: string }) => move_id)).toEqual(ids);
    expect(Object.keys(moves)).toEqual(ids);
  });

  it("内部点を渡さず、僅差と地形の違いを残す", async () => {
    const first = smallMap.candidates[0];
    const detail = first.reason?.detail;
    if (!detail || !first.reason) throw new Error("比較の記録が必要です");
    const options = detail.options.slice(0, 2).map((option, index) => ({
      ...option,
      parts: [{ name: "地形", value: index ? 925 : 1000 }],
    }));
    engine.advisorCandidates.mockResolvedValue({
      candidates: [
        {
          ...first,
          score: 3000,
          reason: {
            ...first.reason,
            score: 3000,
            detail_summary: "次点との総合点の差は 75 です",
            detail: {
              ...detail,
              options,
              decided_by: { kind: "key", name: "総合点", chosen: 3000, runner_up: 2925 },
            },
          },
        },
      ],
    });
    const { value, content } = await run("get_candidates");
    expect(content).not.toMatch(/"(score|detail_summary|chosen|runner_up|parts|value)":/);
    expect(value[0].reason.detail.close).toBe(true);
    expect(value[0].reason.detail.options[1].worse_than_first).toEqual(["地形"]);
    expect(value[0].facts).toEqual(first.facts);
  });

  it("候補の番号と手の対応を覚える", async () => {
    const { value, moves } = await run("get_candidates");
    expect(value).toHaveLength(smallMap.candidates.length);
    for (const { move_id, move, label } of smallMap.candidates) {
      expect(moves[move_id]).toEqual({ move, label });
    }
  });

  it("作戦の完了予定の手番は、どの答えにも入れない", async () => {
    engine.advisorCandidates.mockResolvedValue({
      candidates: [
        {
          ...smallMap.candidates[0],
          reason: {
            ...smallMap.candidates[0].reason,
            operation: {
              purpose: "首都の攻略",
              anchor: { x: 1, y: 1 },
              planned_completion_turn: 987654,
              continued: true,
            },
          },
        },
      ],
    });
    const { content } = await run("get_candidates");
    expect(content).toContain("首都の攻略");
    expect(content).not.toContain("planned_completion_turn");
    expect(content).not.toContain("987654");
  });

  it("進路ごとの比較を tool と一括送信の両方に残す", async () => {
    const north = {
      at: { x: 18, y: 6 },
      landmark: "橋",
      radius: 3,
      own_units: 4,
      enemy_units: 0,
      local_balance: "自軍優勢",
      short_of_force: false,
      highest_demand: false,
      best_capture_opportunity: true,
      main_effort: true,
      reinforce_for: null,
    };
    const routes = [
      north,
      {
        ...north,
        at: { x: 8, y: 18 },
        own_units: 0,
        enemy_units: 5,
        local_balance: "敵軍優勢",
        short_of_force: true,
        highest_demand: true,
        best_capture_opportunity: false,
        main_effort: false,
        reinforce_for: "自軍側で敵の進出を止める",
      },
    ];
    engine.advisorStrategy.mockResolvedValue({ strategy: { ...smallMap.strategy, routes } });
    expect((await run("get_strategy")).value.routes).toEqual(routes);
    expect((await boardSnapshot())?.content).toContain(JSON.stringify(routes));
  });

  it("戦略を返す", async () => {
    expect((await run("get_strategy")).value).toEqual(strategyForLlm(smallMap.strategy));
  });

  it("戦略の地域は、マスの一覧を除き、中心と戦力だけを渡す", async () => {
    const region = { at: { x: 3, y: 7 }, own: 51154, enemy: 24490, featured: true };
    engine.advisorStrategy.mockResolvedValue({
      strategy: { ...smallMap.strategy, regions: [{ ...region, cells: [{ x: 3, y: 7 }] }] },
    });
    expect((await run("get_strategy")).value.regions).toEqual([region]);
  });

  it("手の比較は、番号でも、手の中身でも受け取る", async () => {
    const [first, second] = smallMap.candidates;
    await run("get_candidates");
    const direct = { kind: "wait", unit: 4294967333, to: { x: 1, y: 2 }, target: null };
    const { comparison } = await run(
      "compare_moves",
      JSON.stringify({ moves: [{ move_id: first.move_id }, direct] }),
    );
    // ID を数値で書くモデルがあるので、文字列に直してエンジンへ渡す
    expect(engine.advisorCompare).toHaveBeenCalledWith([
      { move_id: first.move_id },
      { kind: "wait", unit: "4294967333", to: { x: 1, y: 2 } },
    ]);
    expect(comparison).toEqual(smallMap.comparison.slice(0, 2));
    expect(second.move_id).not.toBe(first.move_id);
  });

  it("比べた自分の手も、返ってきた番号で参照できる", async () => {
    const move = { kind: "wait", unit: "4294967333", to: { x: 1, y: 2 } };
    const answer = { ...smallMap.comparison[0], move_id: "9:9", label: "自分の案" };
    engine.advisorCompare.mockResolvedValue({ moves: [answer] });
    const { moves } = await run("compare_moves", JSON.stringify({ moves: [move] }));
    expect(moves["9:9"]).toEqual({ move, label: "自分の案" });
  });

  it.each([
    ["壊れた JSON", "{moves: "],
    ["手の一覧がない", "{}"],
    ["手が空", '{"moves": []}'],
    ["手が物でない", '{"moves": ["攻撃"]}'],
    ["null", "null"],
  ])("引数が%sなら、エンジンを呼ばずにエラーを返す", async (_, args) => {
    const { value } = await run("compare_moves", args);
    expect(value.error.code).toBe("invalid_request");
    expect(calls()).toBe(0);
  });

  it("引数が空文字でも、引数のない tool は動く", async () => {
    expect((await run("get_strategy", "")).value).toEqual(strategyForLlm(smallMap.strategy));
  });

  it("知らない tool は、エラーを返す", async () => {
    expect((await run("execute_move")).value.error.code).toBe("invalid_request");
    expect(calls()).toBe(0);
  });

  it("エンジンが断った理由を、そのまま返す", async () => {
    engine.advisorStrategy.mockResolvedValue({
      error: { code: "game_over", message: "対局が終わっています" },
    });
    expect((await run("get_strategy")).value.error).toEqual({
      code: "game_over",
      message: "対局が終わっています",
    });
  });

  it.each([
    ["敵の手番中", { turnInfo: { turn: 5, phase: "P2", funds: 0 } }],
    ["敵が考えている間", { interactionState: "ai_thinking" as const }],
    ["決着後", { gameOver: { winner: 1 } }],
  ])("%sは、エンジンを呼ばずに断る", async (_, state) => {
    useGameStore.setState(state);
    for (const { function: tool } of TOOLS.slice(0, 5)) {
      const args = JSON.stringify({ moves: [{ move_id: "1:0" }] });
      expect((await run(tool.name, args)).value.error.code).toBe("enemy_turn");
    }
    expect(calls()).toBe(0);
  });

  it("部隊を操作している途中でも答えられる", async () => {
    useGameStore.setState({ interactionState: "unit_selected" });
    expect((await run("get_strategy")).value).toEqual(strategyForLlm(smallMap.strategy));
  });

  it("島マップの答えも、そのまま JSON にできる", async () => {
    showScene(islandMap);
    expect((await run("get_board_analysis")).value.units).toHaveLength(islandMap.units.length);
  });
});
