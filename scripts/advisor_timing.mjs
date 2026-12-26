// 助言の問い合わせにかかる時間を、ブラウザと同じ WASM で測る。
//
// 使い方: `pnpm build:wasm` の後に `node scripts/advisor_timing.mjs`
// 対局の乱数の種は毎回変わるので、盤面と時間は実行ごとに少し変わる。
import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

// 別の場所に作った WASM を測るときは、engine.js のあるディレクトリを引数で渡す
const dir = process.argv[2]
  ? pathToFileURL(`${process.argv[2]}/`)
  : new URL("../web/src/wasm/", import.meta.url);
const { initSync, WasmEngine } = await import(new URL("engine.js", dir));
initSync({ module: readFileSync(new URL("engine_bg.wasm", dir)) });

const TURNS = [3, 6, 10];

/** 問い合わせの時間（ミリ秒）と答え。 */
function measure(ask) {
  const start = performance.now();
  const answer = JSON.parse(ask());
  const ms = performance.now() - start;
  if (answer.error) throw new Error(answer.error.message);
  return ms;
}

const rows = [];
for (const map of ["map_1", "map_3", "map_6"]) {
  const engine = new WasmEngine(map, "square");
  engine.set_player_ai_version(1, "V4");
  engine.set_player_ai_version(2, "V4");
  const turnInfo = () => JSON.parse(engine.get_turn_info());
  for (const turn of TURNS) {
    // P1 の手番の初めまで進める
    const over = () => engine.check_game_over() !== "null";
    while (!over() && (turnInfo().turn < turn || turnInfo().phase !== "P1")) {
      engine.execute_ai_turn();
    }
    if (over()) {
      console.log(`${map}: ${turn} ターン目の前に決着`);
      break;
    }
    const candidates = () => engine.advisor_candidates(5);
    const analyze = () => engine.advisor_analyze();
    const strategy = () => engine.advisor_strategy();
    rows.push({
      map,
      turn,
      units: JSON.parse(engine.get_units()).length,
      // 候補 1 件は V4 の計画と提案だけ。5 件との差が、ほかの手の評価にかかる時間
      "proposal (ms)": measure(() => engine.advisor_candidates(1)),
      "+5 candidates (ms)": measure(candidates),
      "candidates 2nd (ms)": measure(candidates),
      "analysis 1st (ms)": measure(analyze),
      "analysis 2nd (ms)": measure(analyze),
      // V4 の計画は提案のときに済んでいるので、計画の読み取りと購入の見込みだけの時間
      "strategy 1st (ms)": measure(strategy),
      "strategy 2nd (ms)": measure(strategy),
    });
  }
}
for (const row of rows) {
  for (const [key, value] of Object.entries(row)) {
    if (key.endsWith("(ms)")) row[key] = Math.round(value * 10) / 10;
  }
}
console.table(rows);
