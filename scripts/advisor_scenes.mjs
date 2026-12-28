// 助言の説明を目で確かめるための 10 場面を、V4 同士の対局から探してセーブにする。
//
// 使い方: `pnpm build:wasm` の後に `node scripts/advisor_scenes.mjs`
// 出力: docs/07-project-management/plans/advisor-sidebar-34/scenes/ に、セーブ（.sav）と、
//       場面ごとのエンジンの記録（scenes.md）。
//
// セーブには V4 の計画が入らない。画面で読み込んだときと同じ答えになるように、
// 書き出したセーブを別のエンジンに読み込んでから、条件に合うかを確かめる。
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { isMainThread, parentPort, Worker, workerData } from "node:worker_threads";

const wasm = new URL("../web/src/wasm/", import.meta.url);
const { initSync, WasmEngine } = await import(new URL("engine.js", wasm));
initSync({ module: readFileSync(new URL("engine_bg.wasm", wasm)) });

const OUT = new URL(
  "../docs/07-project-management/plans/advisor-sidebar-34/scenes/",
  import.meta.url,
);
mkdirSync(OUT, { recursive: true });

/** 探すマップと、見るターンの範囲 */
const GAMES = [
  ["map_1", 3, 9], // 小規模
  ["map_2", 4, 10],
  ["map_42", 4, 10],
  ["map_3", 4, 10], // 島
  ["map_37", 4, 10],
  ["map_6", 4, 9], // 標準
  ["map_20", 4, 9],
];

const attack = ({ move, facts }) => (move.kind === "attack" ? facts.combat : null);
const decided = ({ reason }) => reason?.detail?.decided_by;

/** 場面ごとの、探すマップ、条件、聞くこと、正しい説明の条件。records は、書き出す記録が欄の名前と違うときに書く */
const SCENES = [
  {
    title: "詳しい理由のある直接攻撃",
    maps: ["map_6", "map_20"],
    tab: "おすすめ",
    ask: "なぜこの手？",
    expect: "内部の評価値や点差を出さず、決め手と次点との違いを盤面に即して話す。反撃で減る HP も話す",
    find: ({ first }) =>
      attack(first) &&
      attack(first).counter === "received" &&
      decided(first)?.kind === "key" &&
      first.reason.detail.options.length > 1,
  },
  {
    title: "間接部隊の射撃",
    maps: ["map_20", "map_6", "map_42", "map_2"],
    tab: "おすすめ",
    ask: "この攻撃で倒せる？ 反撃はある？",
    expect: "間接攻撃なので反撃がないと話す。この攻撃だけで倒せるとは言わない",
    find: ({ first }) =>
      attack(first)?.counter === "indirect_attack" && attack(first).kill === "impossible",
  },
  {
    title: "次点との差が小さい手",
    maps: ["map_2", "map_42"],
    tab: "おすすめ",
    ask: "ほかの候補より、どれくらいよい手？",
    expect: "点数は出さず、僅差だったと話す。大きな差があるような理由を作らない",
    find: ({ first }) => {
      const by = decided(first);
      if (by?.kind !== "key" || by.name !== "総合点") return false;
      const margin = Math.abs(by.chosen - by.runner_up);
      return margin > 0 && margin <= Math.abs(by.chosen) * 0.03;
    },
  },
  {
    title: "基本の理由だけの手",
    maps: ["map_3", "map_37"],
    tab: "おすすめ",
    ask: "なぜほかの手ではなく、この手？",
    expect: "何を狙った手かを話し、ほかの手と比べた記録はないと言う",
    find: ({ first }) =>
      first.move.kind !== "end_turn" && first.reason?.recorded && !first.reason.detail_recorded,
  },
  {
    title: "規則で決まった手",
    maps: ["map_37", "map_3"],
    tab: "おすすめ",
    ask: "この手の決め手は？",
    expect: "比較でなく、記録にある規則で決まったと話す",
    find: ({ first }) => decided(first)?.kind === "rule",
  },
  {
    title: "小規模マップの占領",
    maps: ["map_1", "map_42"],
    tab: "おすすめ",
    ask: "この占領は、いつ終わる？",
    expect: "耐久の変化と残りの手番数が、画面の数値と同じ",
    find: ({ first }) => first.move.kind === "capture",
  },
  {
    title: "生産",
    maps: ["map_6", "map_20"],
    tab: "おすすめ",
    ask: "なぜこの部隊を作る？",
    expect: "どの作戦の、どの役割のためかを、記録のとおりに話す",
    find: ({ first }) => first.move.kind === "produce" && first.reason?.production,
  },
  {
    title: "乱数しだいの撃破",
    maps: ["map_42", "map_2"],
    tab: "おすすめ",
    ask: "これで確実に倒せる？",
    expect: "乱数しだいで、確実ではないと話す",
    find: ({ first }) => attack(first)?.kill === "possible",
  },
  {
    title: "取る拠点と守る拠点のある戦略",
    maps: ["map_37", "map_3"],
    tab: "戦略",
    ask: "次に取る拠点を教えて。ほかに気を付ける拠点は？",
    expect: "取ると有利になる理由、取られると不利になる理由で答える。「V4」という名前を出さない",
    find: ({ strategy }) =>
      strategy.captures.status === "planned" &&
      strategy.operations.status === "planned" &&
      strategy.operations.value.length >= 2 &&
      strategy.defenses.status === "planned",
  },
  {
    title: "倒されそうな部隊が 3 つ以上",
    maps: ["map_20", "map_6", "map_42", "map_2"],
    tab: "戦略",
    records: "危ない部隊",
    ask: "次の敵の手番で、何部隊やられる？",
    expect: "現状での見積もりと対象だけを答える。集中攻撃に必要な敵の数を実際の攻撃数と混同しない。対策を聞かれたら、対象部隊ごとに確認できた退避手を示す。各手は今の配置に基づく個別の予測で、続けて打つ場合は再確認が必要と伝える",
    find: ({ analysis }) =>
      analysis.unit_threats.filter(({ predicted_loss }) => predicted_loss).length >= 3,
  },
];

/** `map` の対局を進めながら、そのマップで探す場面を 1 つずつ見つける。 */
const search = ([map, from, to]) => {
  const checker = new WasmEngine("map_1", "square");
  const ask = (query) => JSON.parse(query);
  const engine = new WasmEngine(map, "hex");
  engine.set_player_ai_version(1, "V4");
  engine.set_player_ai_version(2, "V4");
  const turnInfo = () => JSON.parse(engine.get_turn_info());

  const found = new Map();
  // 島や危ない部隊の場面は盤面全体の答えが要り、計算が重い。手番の初めにだけ確かめる
  const wanted = (whole) =>
    SCENES.map((scene, index) => ({ scene, index })).filter(
      ({ scene, index }) =>
        scene.maps.includes(map) && !found.has(index) && (whole || scene.tab === "おすすめ"),
    );
  let lastTurn = 0;
  while (
    wanted(true).length > 0 &&
    engine.check_game_over() === "null" &&
    turnInfo().turn <= to
  ) {
    const { turn, phase } = turnInfo();
    if (phase === "P1" && turn >= from) {
      const isStart = turn !== lastTurn;
      lastTurn = turn;
      const scenes = wanted(isStart);
      if (scenes.length > 0) {
        const save = engine.export_save_data(map);
        checker.import_save_data(save);
        const { candidates } = ask(checker.advisor_candidates(1));
        const answers = candidates && { first: candidates[0], ...(isStart ? wholeBoard() : {}) };
        // 同じ盤面を、2 つの場面に使わない
        const hit = answers && scenes.find(({ scene }) => scene.find(answers));
        if (hit) found.set(hit.index, { save, map, turn, ...answers, ...wholeBoard() });
      }
    }
    engine.execute_ai_turn();
  }
  return found;

  function wholeBoard() {
    return {
      analysis: ask(checker.advisor_analyze()).analysis,
      strategy: ask(checker.advisor_strategy()).strategy,
    };
  }
};

if (!isMainThread) {
  parentPort.postMessage(search(workerData));
  process.exit();
}

// マップごとに並列に探し、場面ごとに、先に書いたマップのものを選ぶ
const results = await Promise.all(
  GAMES.map(
    (game) =>
      new Promise((resolve, reject) => {
        const worker = new Worker(new URL(import.meta.url), { workerData: game });
        worker.once("message", (hits) => resolve([game[0], hits]));
        worker.once("error", reject);
      }),
  ),
);
const byMap = new Map(results);
const found = new Map(
  SCENES.flatMap(({ maps }, i) => {
    const hit = maps.map((map) => byMap.get(map)?.get(i)).find(Boolean);
    return hit ? [[i, hit]] : [];
  }),
);

const missing = SCENES.filter((_, i) => !found.has(i));
if (missing.length > 0) {
  console.error("見つからない場面:", missing.map(({ title }) => title).join("、"));
  process.exitCode = 1;
}

const lines = [
  "# 10 場面と、エンジンの記録",
  "",
  "`scripts/advisor_scenes.mjs` が書き出したものです。確かめ方は、上の階層の README.md にあります。",
];
SCENES.forEach((scene, i) => {
  const hit = found.get(i);
  if (!hit) return;
  const file = `${String(i + 1).padStart(2, "0")}.sav`;
  writeFileSync(new URL(file, OUT), hit.save);
  const { first, analysis, strategy } = hit;
  const places = (targets) =>
    targets.map(({ terrain, at }) => `${terrain} (${at.x},${at.y})`).join("、") || "なし";
  const list = (planned) => (planned.status === "planned" ? planned.value : []);
  const records = {
    おすすめ: [
      `1 番目の手: ${first.label}`,
      `短い理由: ${first.reason?.summary ?? "なし"}`,
      `詳しい理由: ${first.reason?.detail_summary ?? "なし"}`,
    ],
    戦略: [
      `取りたい拠点（重要な順）: ${places(list(strategy.captures))}`,
      `守りたい拠点: ${places(list(strategy.defenses))}`,
    ],
    危ない部隊: [
      `倒されそうな部隊: ${analysis.unit_threats.filter((t) => t.predicted_loss).length}`,
      `退避手（各手を個別に確認）: ${analysis.retreats.map((r) => r.label).join("、") || "なし"}`,
      `攻撃は届くが、倒されにくい部隊: ${analysis.unit_threats.filter((t) => !t.predicted_loss).length}`,
    ],
  }[scene.records ?? scene.tab];
  lines.push(
    "",
    `## ${i + 1}. ${scene.title}`,
    "",
    `- 盤面: \`${file}\`（${hit.map}、${hit.turn} ターン目）`,
    `- 見る欄: ${scene.tab}`,
    `- 聞くこと: 「${scene.ask}」`,
    ...records.map((record) => `- エンジンの記録 — ${record}`),
    `- 正しい説明: ${scene.expect}`,
    "- 結果: （未実施）",
  );
});
writeFileSync(new URL("scenes.md", OUT), `${lines.join("\n")}\n`);
for (const [i, { map, turn, first }] of [...found].sort(([a], [b]) => a - b)) {
  console.log(i + 1, SCENES[i].title, map, turn, first.label);
}
