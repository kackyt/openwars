// Web のテストで使う、助言の問い合わせの実際の答えを書き出す。
//
// 使い方: `pnpm build:wasm` の後に `node scripts/advisor_fixtures.mjs`
// 対局の乱数の種は毎回変わるので、書き出すたびに盤面は少し変わる。
import { readFileSync, writeFileSync } from "node:fs";

const wasm = new URL("../web/src/wasm/", import.meta.url);
const { initSync, WasmEngine } = await import(new URL("engine.js", wasm));
initSync({ module: readFileSync(new URL("engine_bg.wasm", wasm)) });

// 小規模マップと島マップ
for (const [map, turn] of [
  ["map_1", 5],
  ["map_3", 7],
]) {
  const engine = new WasmEngine(map, "hex");
  engine.set_player_ai_version(1, "V4");
  engine.set_player_ai_version(2, "V4");
  const turnInfo = () => JSON.parse(engine.get_turn_info());
  while (turnInfo().turn < turn || turnInfo().phase !== "P1") engine.execute_ai_turn();

  const { candidates } = JSON.parse(engine.advisor_candidates(5));
  const moves = candidates.slice(0, 3).map(({ move_id }) => ({ move_id }));
  const fixture = {
    topology: "hex",
    turnInfo: turnInfo(),
    map: JSON.parse(engine.get_map()),
    units: JSON.parse(engine.get_units()),
    properties: JSON.parse(engine.get_properties()),
    candidates,
    analysis: JSON.parse(engine.advisor_analyze()).analysis,
    strategy: JSON.parse(engine.advisor_strategy()).strategy,
    comparison: JSON.parse(engine.advisor_compare(JSON.stringify(moves))).moves,
  };
  const file = new URL(
    `../web/src/features/advisor/testing/${map.replace("_", "")}.json`,
    import.meta.url,
  );
  writeFileSync(file, `${JSON.stringify(fixture)}\n`);
  console.log(map, candidates[0].label, fixture.units.length);
}
