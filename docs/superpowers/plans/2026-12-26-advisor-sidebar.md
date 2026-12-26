# 助言サイドバーと LLM との会話（#34）Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Web 版の右側に助言のサイドバーを付け、おすすめ・戦略・脅威をマップの強調とともに見せ、LLM に質問できるようにする。

**Architecture:** `web/src/features/advisor/` に閉じた機能として作る。エンジンの答えを `advisorStore` に持ち、純粋関数が「マップに何を描くか」のデータ（`OverlayModel`）へ変換し、Pixi のレイヤーはそれを描くだけにする。LLM との会話は、通信（`client`）、tool の往復（`conversation`）、表示（`ChatPanel`）に分け、メインスレッドの非同期処理で動かす。

**Tech Stack:** TypeScript 5.6、React 18、Mantine 7、@pixi/react 7、zustand 5、vanilla-extract、comlink、vitest 4。

**Spec:** `docs/superpowers/specs/2026-12-25-llm-advisor-design.md`（7〜9 章。8.1 と 8.3 を除く。10.5）、画面の見本 `docs/superpowers/specs/2026-12-25-llm-advisor-mockup.html`、Issue #34

**前提:** `2026-12-26-map-zoom.md`（#144）が終わっていること。このブランチは #144 のブランチの上に作る。

## 先に測った結果（2026-12-26、ビルド済みの WASM、V4 同士、ヘックス）

| 盤面 | 候補（最初） | 分析 | 戦略 | 分析の大きさ（うち `threat_cells` 以外） |
|---|---|---|---|---|
| map_1 の 5 ターン目（30 部隊） | 44 ms / 6,235 字 | 10 ms | 27 ms / 6,110 字 | 7,921 字（5,773 字） |
| map_6 の 6 ターン目（69 部隊） | 237 ms / 2,874 字 | 209 ms | 112 ms / 10,141 字 | 15,382 字（4,024 字） |
| map_3 の 7 ターン目（51 部隊） | 127 ms / 2,886 字 | 92 ms | 21 ms / 7,087 字 | 18,573 字（1,973 字） |

## 決めたこと

1. **「実行する」と「この手番は任せる」のボタンは付けない。** #35 の範囲である。
2. **盤面の新しさは、Web 側の通し番号 `revision` で見る。** エンジンの版はロードで 0 に戻るので、`move_id`（「版:番号」）はロードの前後で重なりうる。`gameStore` の盤面が変わるたびに `revision` を進め、求めたときと違う答えは捨てる。
3. **見ている欄に要るものだけを求める。** おすすめは候補と分析、戦略は戦略と分析、脅威は分析。
4. **LLM には `threat_cells` を送らない。** 代わりに、全部隊と全拠点の一覧（ID、兵種、座標、HP、持ち主）を添える。自由文の「戦車で歩兵を攻撃したら？」を手に直すには、脅威に出ない部隊の ID も要るためである。
5. **`planned_completion_turn` は表示も送信もしない。** 首都の攻略では勝利予定の手番と同じ値になり、設計書 6.9 の「表示しない」に反する。
6. **LLM の返答の書式:** 部隊は `[[unit:ID]]`、拠点は `[[base:x,y]]`、手は `[[move:ID]]`。LLM の見立ては `<opinion>` と `</opinion>` で囲む。返答は文字として描き、HTML にも Markdown にもしない。
7. **好機（撃破できる攻撃、できる占領）は、おすすめの欄の下に「ほかにできる攻撃と占領」として置く。** 設計書に置き場所の指定がない。候補と同じく、比較に加えられる。
8. **首都へ進む帯は、自軍の首都から敵の首都へ引く。** エンジンは進路を返さないので、向きだけを示す。
9. **選択肢の tool だけで返答が終わったら、LLM をもう一度呼ばない。** 本文があるときに限る。料金はプレイヤーが払うためである。

## Global Constraints

- パッケージ管理は `pnpm` だけを使う。依存パッケージは増やさない。OpenAI の公式 SDK は使わない。
- 「おすすめ」「戦略」「脅威」は WASM の結果だけで表示し、LLM を使わない。
- LLM を呼ぶのは、会話の欄で選択肢を押すか、発言したときだけ。接続テストとモデル一覧の取得は、設定画面のボタンを押したときだけ。
- 手を実行する tool を LLM に渡さない。
- 送るヘッダーは `Authorization` と `Content-Type` だけにする。`redirect: "error"`、`credentials: "omit"`、`referrerPolicy: "no-referrer"` を付ける。
- 接続先は `https` に限る。`localhost` と `127.0.0.1` だけは `http` を許す。
- API キーは `localStorage` にだけ保存する。セーブデータ、コンソールのログ、Google Analytics に含めない。会話の内容も Google Analytics に送らない。
- LLM の返答は、HTML として解釈しない（`dangerouslySetInnerHTML` を使わない）。
- tool の往復は、1 回の返答で 6 回まで。
- HP は 10 段階で大きく、G は小さく示す。ダメージは「HP 10 → 4〜5」のように HP の変化で示す。
- 色だけで区別せず、形や番号も変える。
- 敵 AI の手番中は、エンジンへ問い合わせを送らない。決着後と、部隊を操作している途中は、問い合わせのボタンを無効にする。
- ゲームのルールの計算を Web 側に書かない。
- ソースコードに日本語のコメントを入れる。
- 各タスクの終わりに `pnpm -C web test`、`pnpm -C web lint`、`pnpm -C web exec tsc --noEmit -p .` を通す。テストで実際の API を呼ばない。
- 作業ツリーには関係のない未追跡ファイルが多い。`git add` は、変更したファイルを 1 つずつ指定する。

## Review Focus

1. **返答を待つ間に End Turn を押す、自分で手を打つ** → 敵の手番中の tool はエンジンを呼ばず「敵の手番中」と LLM に返す。返答には「盤面が変わりました」と出る。Task 8 で確かめる。
2. **返答を待つ間にロードする** → 通信を止め、会話を消す。前の対局の返答が新しい会話に混ざらない。Task 8 で確かめる。
3. **ストリームの切れ目が、行、文字（UTF-8）、tool の引数の途中に来る。接続が途中で切れる** → 文字化けせず、引数がつながる。切れたら「中断」と出し、届いた分は残す。Task 7 で確かめる。
4. **LLM が、知らない ID、壊れた JSON の引数、閉じていない `[[` を返す** → 札にせず、壊れた引数は tool のエラーとして LLM に返し、画面は崩れない。Task 8 と 9 で確かめる。
5. **接続先に、末尾の `/`、空白、`/chat/completions` まで貼り付ける。`localStorage` が使えない、中身が壊れている** → 正しい URL に直し、保存できなくても画面は動く。Task 6 で確かめる。

## File Structure

| ファイル（`web/src/features/advisor/` の下） | 役割 |
|---|---|
| `types.ts` | エンジンの答えの型。`engine/src/advisor` の `Serialize` と同じ項目名（snake_case）のまま |
| `api.ts` | Worker の答えから `error` を取り出し、例外にする |
| `store/advisorStore.ts` | 開閉、欄、選んだ対象、エンジンの答え、比較 |
| `store/llmSettingsStore.ts` | 接続先、キー、モデル、tool の対応 |
| `store/chatStore.ts` | 会話の一覧、送信、中止、使用トークン |
| `overlay/model.ts` | `OverlayModel` と、重ね合わせ |
| `overlay/recommend.ts` `strategy.ts` `threat.ts` `refs.ts` | 欄ごと、返答の札ごとの強調表示 |
| `overlay/outline.ts` | 攻撃が届く範囲の輪郭線 |
| `overlay/AdvisorLayer.tsx` | `OverlayModel` を Pixi で描く |
| `llm/client.ts` | 通信、ストリームの解析、エラーの分類、モデル一覧、接続テスト |
| `llm/tools.ts` | tool の定義と、呼ばれたときの処理 |
| `llm/view.ts` | エンジンの答えを、LLM へ送る形に縮める |
| `llm/prompt.ts` | システムプロンプト |
| `llm/conversation.ts` | tool の往復と、送る履歴の組み立て |
| `llm/reply.ts` | 返答を、文、札、見立てに分ける |
| `llm/choices.ts` | 選択肢の検証と、定型の選択肢 |
| `components/` | `AdvisorSidebar`、`RecommendTab`、`HpCard`、`CompareTable`、`DecisionRecord`、`StrategyTab`、`ThreatTab`、`ChatPanel`、`LlmSettingsModal` |
| `testing/` | 実際の WASM から取った答え（JSON）と、テストの補助 |

ほかに `web/src/worker/engineWorker.ts`（問い合わせ 4 つ）、`web/src/store/gameStore.ts`（`gameEpoch`）、`web/src/store/cameraStore.ts`（見る範囲の移動）、`GameCanvas`、`UnitLayer`、`App.tsx`、`TurnIndicator` を変える。

---

### Task 1: エンジンの答えを受け取る

**Files:** Create `types.ts`, `api.ts`, `api.test.ts`, `testing/map1.json`, `testing/map3.json`, `testing/fixtures.ts`, `scripts/advisor_fixtures.mjs`。Modify `web/src/worker/engineWorker.ts`(+test), `web/src/store/gameStore.ts`(+test)

**Interfaces:** Produces
```ts
// types.ts（主なもの。残りの項目は engine/src/advisor/{analysis,candidates,compare,facts,reason,detail}.rs と strategy/ のとおり）
export interface Cell { x: number; y: number }
export type ProposedMove =
  | { kind: "wait" | "capture"; unit: string; to: Cell }
  | { kind: "attack" | "supply" | "merge"; unit: string; to: Cell; target: string }
  | { kind: "load"; unit: string; to: Cell; transport: string }
  | { kind: "drop"; unit: string; to: Cell; cargo: string; drop_to: Cell }
  | { kind: "produce"; site: Cell; unit_type: string }
  | { kind: "end_turn" };
export type MoveInput = { move_id: string } | ProposedMove;
export type Planned<T> = { status: "planned"; value: T } | { status: "none"; note: string };
// HpValue, HpChange, CombatFacts, CaptureFacts, ProductionFacts, Exposure, MoveFacts, DecisionReason, DetailReason,
// Candidate, ComparedMove, SideStanding, UnitThreatView, ThreatCell, PropertyThreatView, Opportunity, BoardAnalysis,
// CaptureTarget, DefenseTarget, OperationView, ProductionPlan, PlanChanges, VictoryPlan, HoldLineView, Strategy
export type AdvisorErrorCode = "stale_board" | "game_over" | "out_of_sync" | "unknown_move" | "no_proposal" | "illegal_move" | "invalid_request";

// engineWorker.ts。JSON を読んだだけの値を返す（例外は Comlink を通ると型を失うため、error もそのまま返す）
advisorAnalyze(): Promise<unknown>; advisorStrategy(): Promise<unknown>;
advisorCandidates(limit: number): Promise<unknown>; advisorCompare(moves: MoveInput[]): Promise<unknown>;

// api.ts
export class AdvisorQueryError extends Error { readonly code: AdvisorErrorCode }
export const queryAnalysis: (worker: Remote<EngineWorker>) => Promise<BoardAnalysis>;
export const queryStrategy: (worker: Remote<EngineWorker>) => Promise<Strategy>;
export const queryCandidates: (worker: Remote<EngineWorker>, limit?: number) => Promise<Candidate[]>; // 既定 5
export const queryCompare: (worker: Remote<EngineWorker>, moves: MoveInput[]) => Promise<ComparedMove[]>;

// gameStore。新しい対局とロードのたびに 1 進む
gameEpoch: number;
```

`advisor_fixtures.mjs` は、map_1 の 5 ターン目と map_3 の 7 ターン目（ヘックス、V4 同士、P1 の手番の初め）の候補、分析、戦略、上位 3 手の比較、部隊、拠点、マップを 1 つの JSON に書き出す。

- [ ] **Step 1: 失敗するテストを書く** — `error` の答えが `AdvisorQueryError`（`code` と日本語の `message`）になる。取った JSON の候補の 1 番目が `rank: 1` で読める。`initEngine`、`initAndLoadSaveString`、`loadGame`、`uploadSaveData` のそれぞれで `gameEpoch` が 1 進む。Worker の 4 つの関数が、WASM の同じ名前の関数へ引数を渡す（比較は JSON の文字列）。
- [ ] **Step 2: 失敗を確かめる** — `pnpm -C web test`
- [ ] **Step 3: 実装し、JSON を書き出す** — `node scripts/advisor_fixtures.mjs`
- [ ] **Step 4: 通ることを確かめる**
- [ ] **Step 5: コミット** — `feat(advisor): Web から助言の問い合わせを呼べるようにする (Refs #34)`

---

### Task 2: サイドバーの枠と状態

**Files:** Create `store/advisorStore.ts`(+test), `components/AdvisorSidebar/`(+test)。Modify `App.tsx`, `App.css.ts`, `TurnIndicator/index.css.ts`, `ZoomControls/index.css.ts`, `GameCanvas/index.tsx`, `cameraStore.ts`(+test)

**Interfaces:**
- Consumes: Task 1、`useCameraStore`
- Produces:
```ts
export type AdvisorTab = "recommend" | "strategy" | "threat";
export type AdvisorTarget =
  | { kind: "candidate"; moveId: string } | { kind: "opportunity"; move: ProposedMove }
  | { kind: "capture" | "defense"; at: Cell } | { kind: "unit"; id: string };
export interface Loadable<T> { status: "idle" | "loading" | "ready" | "error"; value: T | null; message: string | null }
interface AdvisorState {
  open: boolean; tab: AdvisorTab; pinned: AdvisorTarget | null; hovered: AdvisorTarget | null;
  revision: number;
  candidates: Loadable<Candidate[]>; analysis: Loadable<BoardAnalysis>; strategy: Loadable<Strategy>;
  setOpen(open: boolean): void; setTab(tab: AdvisorTab): void;
  pin(target: AdvisorTarget | null): void; hover(target: AdvisorTarget | null): void;
  refresh(): Promise<void>;   // 開いていて canAsk のときだけ、見ている欄に要る答えを求める
}
export const canAsk: (game: GameState) => boolean;          // 人間の手番、決着前、interactionState が idle
export const canQueryEngine: (game: GameState) => boolean;  // 人間の手番、決着前、ai_thinking でない（操作の途中は可）
export const startAdvisorSync: () => () => void;            // gameStore を見張り、revision を進めて refresh する。外す関数を返す

// cameraStore に加える
focusCells(cells: Cell[]): void;   // 囲む範囲が入る倍率（1 マスの余白、上限 1.5）で中央に置く
revealCells(cells: Cell[]): void;  // 1 つでも画面の外にあるときだけ、倍率を変えずに中央へ動かす
```

決まり:
- 幅は 390px。窓の幅が 900px 以上なら盤面の表示領域を狭め、900px 未満なら盤面に重ねる。`appContainer` の CSS 変数 `--sidebar-width` を使い、ターン表示と倍率のボタンをその分だけ左へ寄せる。
- 「助言を開く」ボタンはターン表示の下。「×」と A キー（入力欄の中、修飾キー付き、`isComposing` のときを除く）でも切り替わる。開閉は `localStorage` の `openwars_advisor_open` に覚え、最初は閉じておく。
- 閉じている間は問い合わせない。`pinned`、`tab`、会話は残す。
- `revision` は、`gameStore` の `unitData`、`propertyData`、`turnInfo` のどれかが入れ替わると進む。`refresh` は、盤面が変わったときと、操作が終わって `idle` に戻ったときに呼ぶ（降車を途中でやめると、画面の同期なしにエンジンの盤面だけが進むため）。
- 盤面が変わった後の `pinned`: 候補は同じ `move` が新しい一覧にあればその番号へ付け替え、部隊と拠点は残っていれば保つ。なければ外す。
- 答えを求めている間は、欄に「考え中」と出す。
- `stale_board` は 1 回だけ求め直す。ほかのエラーは `message` を欄に出し、「もう一度」のボタンを付ける。
- カメラの移動は 250ms で動かし、`prefers-reduced-motion` のときはすぐに移す。ドラッグとホイールで打ち切る。

- [ ] **Step 1: 失敗するテストを書く**
  ```ts
  it("閉じている間は、盤面が変わってもエンジンに問い合わせない", () => {});
  it("敵の手番中、操作の途中、決着後は問い合わせない", () => {});
  it("待っている間に盤面が変わった答えは捨て、新しい盤面で求め直す", () => {});
  it("閉じて開き直すと、欄と選んでいた対象が戻る", () => {});
  it("盤面が変わったら、同じ手の候補は新しい番号へ付け替え、なくなった対象は外す", () => {});
  it("A キーで開閉し、入力欄の中と Ctrl+A では反応しない", () => {});
  it("狭い窓では盤面の表示領域を狭めない", () => {});             // 1200 → 810、800 → 800
  it("focusCells の後、渡したマスがすべて画面に入る", () => {});
  it("revealCells は、見えているマスだけなら動かさない", () => {});
  ```
- [ ] **Step 2: 失敗を確かめる** — `pnpm -C web test`
- [ ] **Step 3: 実装する**
- [ ] **Step 4: 通ることを確かめる**
- [ ] **Step 5: コミット** — `feat(advisor): 開閉できる助言サイドバーの枠を追加する (Refs #34)`

---

### Task 3: おすすめの欄と比較

**Files:** Create `overlay/model.ts`, `overlay/recommend.ts`(+test), `overlay/AdvisorLayer.tsx`, `components/RecommendTab/`, `components/HpCard/`, `components/CompareTable/`, `components/DecisionRecord/`(+tests)。Modify `GameCanvas`, `UnitLayer`, `advisorStore.ts`

**Interfaces:**
- Consumes: Task 1、2
- Produces:
```ts
export type Tone = "own" | "enemy" | "gold" | "shield" | "danger" | "caution" | "plain" | "muted";
export interface OverlayModel {
  dim: number;                       // 盤面の暗さ 0〜1
  litUnits: string[] | null;         // 明るく残す部隊。null は全部
  boxes: { cell: Cell; tone: Tone; dashed?: boolean; fill?: number; strong?: boolean }[];
  areas: { level: 1 | 2 | 3; cells: Cell[]; style: "outline" | "fill" }[];
  bands: { from: Cell; to: Cell }[];
  arrows: { from: Cell; to: Cell; tone: Tone; dotted?: boolean; head?: boolean }[];
  ghosts: { sprite: { unitType: string; faction: string }; cell: Cell; bubble?: boolean }[];
  badges: { cell: Cell; text: string; shape: "circle" | "shield"; tone: Tone }[];
  labels: { cell: Cell; text: string; tone: Tone; place: "above" | "below" }[];
}
export const EMPTY_OVERLAY: OverlayModel;
export const mergeOverlays: (base: OverlayModel, extra: OverlayModel) => OverlayModel;
export const overlayCells: (overlay: OverlayModel) => Cell[];   // 見る範囲を決めるのに使う
export interface BoardView { units: UnitData[]; properties: PropertyData[]; faction: string }
export const moveOverlay: (move: ProposedMove, facts: MoveFacts | null, board: BoardView, order: number | null) => OverlayModel;
export const recommendOverlay: (candidates: Candidate[], shown: AdvisorTarget | null, board: BoardView) => OverlayModel;

export interface HpText { before: number; min: number; max: number; text: string }
export const hpText: (change: HpChange) => HpText;   // 表示用の値。min = max なら「10 → 4」、違えば「10 → 4〜5」

// advisorStore に加える
compareList: MoveInput[];               // 2〜4 件
comparison: Loadable<ComparedMove[]>;
toggleCompare(move: MoveInput): void;   // 盤面が変わったら空にする

// GameCanvas の props
interface GameCanvasProps { underUnits?: ReactNode; overUnits?: ReactNode; unitAlpha?: (unitId: string) => number }
```

決まり:
- 色は見本と同じ: 金 `0xffc936`、盾 `0x7fe3ff`、危険 `0xff5a4f`、注意 `0xffb066`、自軍 `0x9fe8b4`、敵 `0xff8a80`。
- 移動しない手は矢印を出さず、マスの枠だけにする。攻撃は移動先から標的への矢印も出す。
- 敵の HP は標的の上、自軍の HP は移動先の下に出す。反撃がなければ自軍の HP の代わりに、カードに「反撃なし（間接攻撃）」「反撃なし（相手は反撃できない）」と書く。
- `HpCard` は、10 個の目盛りのうち `min` 個を塗り、`max` までを斜線にする。G はその下に小さく「損害 約 810G」。`kill` は「確実に倒せる」「乱数しだいで倒せる」と書く。
- 占領は「耐久 200 → 100」と「あと N 手番」（`turns_to_complete`）、生産は費用と残る資金を出す。
- `reason.summary` と `reason.detail_summary` をそのまま出す。`recorded` が偽なら「記録なし」。
- `DecisionRecord` は折りたたみで、判断の層、優先度、任務、作戦、比べた手とその値、決め手を出す。`score` には「勝率ではありません」を添える。
- `CompareTable` の行: 敵の HP、自軍の HP、撃破の見込み、反撃、与える・受ける損害（G、小さく）、占領の進み、費用、地形の防御、次の敵手番に届く敵の数、一番痛い 1 発、倒されそうか、V4 の順位（一覧にない手は「候補外」）。「次の敵手番」の 3 行には「見積もり」と付ける。合法でない手は、理由だけを出す。
- 地形に関係しない `end_turn` は、候補の一覧にだけ出し、マップには何も描かない。

- [ ] **Step 1: 失敗するテストを書く**
  ```ts
  it("hpText は表示用の値で、幅がなければ 1 つの数にする", () => {});      // map_1 の 1 番目: enemy → {before:10,min:2,max:3,text:"10 → 2〜3"}
  it("攻撃のおすすめで、標的の枠、矢印、敵と自軍の HP、ほかの候補の番号が出る", () => {});
  it("関係のない部隊は暗くする", () => {});                                // litUnits に選んだ手とほかの候補の部隊だけ
  it("動かずに撃つ手では、移動の矢印を出さない", () => {});
  it("生産と手番終了の候補でも例外にならない", () => {});
  it("行に触れるとその手の強調に変わり、離すと選んだ手に戻る", () => {});
  it("2 手を選ぶと比較が出て、合法でない手は理由だけが出る", () => {});
  it("記録のない理由は「記録なし」と出る", () => {});
  it("判断の記録に、作戦の完了予定の手番を出さない", () => {});
  ```
- [ ] **Step 2: 失敗を確かめる** — `pnpm -C web test`
- [ ] **Step 3: 実装する**
- [ ] **Step 4: 通ることを確かめる**
- [ ] **Step 5: コミット** — `feat(advisor): おすすめの手と比較を、マップの強調とともに表示する (Refs #34)`

---

### Task 4: 戦略の欄

**Files:** Create `overlay/strategy.ts`(+test), `components/StrategyTab/`(+test)。Modify `advisorStore.ts`

**Interfaces:**
- Consumes: Task 3 の `OverlayModel`
- Produces:
```ts
export interface StrategyLayers { take: boolean; hold: boolean; make: boolean; advance: boolean }  // 既定はすべて true。advisorStore が持つ
export const strategyOverlay: (strategy: Strategy, shown: AdvisorTarget | null, layers: StrategyLayers, board: BoardView) => OverlayModel;
```

決まり:
- 取る拠点は金の枠と優先順の番号、守る拠点は水色の点線の枠と盾（中に敵の占領完了までの手番数。`enemy` が null なら「−」）、作る部隊は施設からの吹き出し、首都へ進む向きは太い帯。4 つとも切り替えられる。
- 行に触れる、または選ぶと、取る拠点は `units` から拠点へ、守る拠点は `enemy.unit` から拠点への線を足す。
- 欄の上に、両軍の収入、拠点数、部隊の総額を並べる。
- 一覧は「V4 が取る拠点」「V4 が守る拠点」と、「V4 の計画にはない拠点」（`other_captures`、`other_threats`）を見出しで分ける。計画にない拠点はマップに出さず、行に触れたときだけ `muted` の枠で示す。
- 拠点の行に、狙う理由（`reasons`）、担当の数、自軍と敵の手番数（「今の見込み」）を出す。作戦の `shortfall` と `blocked` は、作戦ごとの折りたたみに出す。
- `Planned` が `none` なら `note` をそのまま出す。`assumptions` を欄の下に出す。生産が `estimate` なら「見込み」と付ける。

- [ ] **Step 1: 失敗するテストを書く**
  ```ts
  it("取る拠点に番号、守る拠点に盾と手番数が出る", () => {});
  it("行に触れたときだけ、担当部隊や狙う敵からの線が出る", () => {});
  it("切り替えを消すと、その種類だけが消える", () => {});
  it("計画にない拠点は、V4 の計画と別の見出しに出て、マップには出ない", () => {});
  it("計画がない項目は「計画なし」と出る", () => {});
  it("盤面から消えた担当部隊の線は描かない", () => {});
  ```
- [ ] **Step 2: 失敗を確かめる** → **Step 3: 実装する** → **Step 4: 通ることを確かめる** — `pnpm -C web test`
- [ ] **Step 5: コミット** — `feat(advisor): V4 の戦略を、拠点の印とともに表示する (Refs #34)`

---

### Task 5: 脅威の欄

**Files:** Create `overlay/outline.ts`(+test), `overlay/threat.ts`(+test), `components/ThreatTab/`(+test)。Modify `advisorStore.ts`

**Interfaces:** Produces
```ts
/** マスの集まりの外周。等倍のマップ座標 */
export const outlineSegments: (cells: Cell[], topology: Topology) => { from: Point; to: Point }[];
export const threatLevel: (attackers: number) => 1 | 2 | 3;   // 1 → 1、2〜3 → 2、4 以上 → 3
export type ThreatStyle = "outline" | "fill";                 // 既定は outline。advisorStore が持つ
export const threatOverlay: (analysis: BoardAnalysis, shown: AdvisorTarget | null, style: ThreatStyle, board: BoardView) => OverlayModel;
```

決まり:
- 段階 n の線は、段階 n 以上のマスを囲む。色と太さは `0xffd0a8` 3px、`0xff9147` 4px、`0xff2d1f` 6px。塗りの濃さは 0.16、0.34、0.55。
- ヘックスの奇数行は半マスずれるので、上下の辺は左右の半分ずつに分けて判定する。
- 攻撃が届く部隊に「!」を付ける。`predicted_loss` は赤、それ以外は橙にし、一覧も「倒されそうな部隊」「攻撃は届くが、倒されにくい部隊」に分ける。
- 行には「敵 N 部隊で倒される」（`attackers_to_kill` が null なら「全部に攻撃されても残る」）と、一番痛い 1 発の HP の変化を出す。
- 占領されそうな拠点（`property_threats`）も一覧に出し、盾と手番数で示す。
- `assumptions` を欄の下に出す。

- [ ] **Step 1: 失敗するテストを書く**
  ```ts
  it("1 マスの外周は 4 辺ぶん", () => {});                                  // square 4 本、hex は上下が半分ずつで 6 本
  it("隣り合うマスの間の辺は出ない（スクエア、ヘックスの偶数行と奇数行）", () => {});
  it("4 部隊以上の範囲は、3 段階の線すべての内側にある", () => {});
  it("部隊を選ぶと、狙ってくる敵からの線だけが出て、ほかの部隊は暗くなる", () => {});
  it("倒されそうな部隊と、倒されにくい部隊を分けて並べる", () => {});
  ```
- [ ] **Step 2: 失敗を確かめる** → **Step 3: 実装する** → **Step 4: 通ることを確かめる** — `pnpm -C web test`
- [ ] **Step 5: コミット** — `feat(advisor): 次の敵手番に攻撃が届く範囲と、危ない部隊を表示する (Refs #34)`

---

### Task 6: 接続の設定

**Files:** Create `store/llmSettingsStore.ts`(+test), `components/LlmSettingsModal/`(+test)

**Interfaces:** Produces
```ts
export interface LlmSettings { baseUrl: string; apiKey: string; model: string; toolSupport: boolean }  // toolSupport の既定は true
export const PRESETS: { name: string; baseUrl: string }[];
// OpenAI https://api.openai.com/v1 、OpenRouter https://openrouter.ai/api/v1 、Vercel AI Gateway https://ai-gateway.vercel.sh/v1
export const normalizeBaseUrl: (input: string) => { ok: true; url: string } | { ok: false; reason: string };
interface LlmSettingsState extends LlmSettings {
  update(patch: Partial<LlmSettings>): void;   // baseUrl の origin が変わったら apiKey を空にする
  forgetKey(): void;
}
export const isConfigured: (settings: LlmSettings) => boolean;   // URL、キー、モデルがそろっている。localhost はキーなしでも可
```

決まり:
- 保存先は `localStorage` の `openwars_llm_settings` だけ。読み書きは `try/catch` で囲む。
- `normalizeBaseUrl` は、前後の空白、末尾の `/`、末尾の `/chat/completions` を取り除く。`https` でない URL（`localhost` と `127.0.0.1` を除く）、ユーザー名やパスワードを含む URL は断る。
- 設定画面に、キーの削除ボタンと、次の 3 つを書く: 「キーはこのブラウザにだけ保存し、指定した接続先にだけ送ります」「共用の端末では、キーを保存しないでください」「盤面の情報と会話は、接続先へ送られます」。
- キーの入力欄は `type="password"`、`autoComplete="off"`。

- [ ] **Step 1: 失敗するテストを書く** — URL の直し方と断り方（`https://x/v1/`、`" https://x/v1/chat/completions "`、`http://x/v1`、`http://localhost:1234/v1`、`http://localhost.evil.com/v1`、`https://u:p@x/v1`、`abc`）。ホストを変えるとキーが消え、パスだけの変更では残る。壊れた JSON と、`setItem` が例外を投げるときも動く。`downloadSaveData` と `saveGame` の中身にキーが入らない。
- [ ] **Step 2: 失敗を確かめる** → **Step 3: 実装する** → **Step 4: 通ることを確かめる** — `pnpm -C web test`
- [ ] **Step 5: コミット** — `feat(advisor): LLM の接続先、キー、モデルを設定できるようにする (Refs #34)`

---

### Task 7: LLM との通信

**Files:** Create `llm/client.ts`(+test)。Modify `components/LlmSettingsModal/`(+test)

**Interfaces:**
- Consumes: `LlmSettings`
- Produces:
```ts
export type WireMessage =
  | { role: "system" | "user"; content: string }
  | { role: "assistant"; content: string | null; tool_calls?: WireToolCall[] }
  | { role: "tool"; tool_call_id: string; content: string };
export interface WireToolCall { id: string; type: "function"; function: { name: string; arguments: string } }
export interface ToolDefinition { type: "function"; function: { name: string; description: string; parameters: object } }
export type LlmErrorKind = "auth" | "not_found" | "bad_request" | "quota" | "server" | "interrupted" | "unreachable" | "aborted";
export class LlmError extends Error { readonly kind: LlmErrorKind; readonly partial: string }  // partial は、届いていた本文
export interface ChatRequest { messages: WireMessage[]; tools?: ToolDefinition[]; toolChoice?: "auto" | "none" }
export interface ChatResult { text: string; toolCalls: WireToolCall[]; totalTokens: number | null }
export const streamChat: (settings: LlmSettings, request: ChatRequest, onText: (delta: string) => void, signal: AbortSignal) => Promise<ChatResult>;
export const listModels: (settings: LlmSettings, signal: AbortSignal) => Promise<string[]>;
export const testConnection: (settings: LlmSettings, signal: AbortSignal) => Promise<{ toolSupport: boolean }>;
```

| `kind` | 条件 | 画面の文 |
|---|---|---|
| `auth` | 401、403 | API キーが正しくないか、このモデルを使う権限がありません |
| `not_found` | 404、または 200 なのに JSON でもストリームでもない | 接続先 URL かモデル名が正しくありません |
| `bad_request` | 400、422、そのほかの 4xx | 接続先が依頼を受け付けませんでした。モデルと tool 対応の設定を確かめてください |
| `quota` | 402、429 | 利用上限に達したか、残高が足りません |
| `server` | 5xx、ストリーム中の `error` | 接続先で障害が起きています。しばらくしてからもう一度試してください |
| `interrupted` | `finish_reason` も `[DONE]` も届かずに終わった | 応答が途中で切れました |
| `unreachable` | `fetch` の `TypeError` | 接続できません。URL が正しいか、ブラウザからの接続を許可している接続先かを確かめてください |
| `aborted` | プレイヤーが止めた | 止めました |

決まり:
- 本文は `{ model, messages, stream: true, stream_options: { include_usage: true } }` に、tool があれば `tools` と `tool_choice` を足す。`max_tokens` と `temperature` は送らない（受け付けないモデルがある）。
- エラーの文に、接続先が返した `error.message` を 300 字まで添える。キーが含まれていれば伏せる。
- 接続テストは、引数のない tool を 1 つ付けて「tool を呼んでください」と頼む。呼ばれたら対応あり。400、404、422 か、呼ばれなければ、tool なしでもう一度送り、成功したら対応なし。

- [ ] **Step 1: 失敗するテストを書く** — `fetch` を差し替え、`ReadableStream` で 1 バイトずつ、または途中で切って流す。
  ```ts
  it("送るヘッダーは Authorization と Content-Type だけで、送り先は指定した URL だけ", () => {});
  it("日本語の途中で切れても、文字化けしない", () => {});
  it("tool の引数が分かれて届いても、2 つの呼び出しがそれぞれつながる", () => {});
  it("行の前の「: keep-alive」と空行を読み飛ばす", () => {});
  it("最後の usage から合計トークン数を返し、なければ null", () => {});
  it("途中で切れたら interrupted になり、届いた本文が partial に残る", () => {});
  it.each(表の条件)("状態を区別する", () => {});
  it("エラーの文にキーを含めない", () => {});
  it("tool を断るモデルは、接続テストで対応なしになる", () => {});
  ```
- [ ] **Step 2: 失敗を確かめる** → **Step 3: 実装する**（設定画面に「モデルの一覧を取得」と「接続テスト」を足す。一覧が取れなければ手入力） → **Step 4: 通ることを確かめる** — `pnpm -C web test`
- [ ] **Step 5: コミット** — `feat(advisor): OpenAI 互換 API とストリーミングで通信する (Refs #34)`

---

### Task 8: 会話の組み立て

**Files:** Create `llm/tools.ts`, `llm/view.ts`, `llm/prompt.ts`, `llm/conversation.ts`, `llm/choices.ts`, `store/chatStore.ts`（それぞれ +test）

**Interfaces:**
- Consumes: Task 1、2、6、7
- Produces:
```ts
export type ToolName = "get_board_analysis" | "get_candidates" | "compare_moves" | "get_strategy" | "offer_choices";
export const TOOLS: ToolDefinition[];

export type Choice =
  | { kind: "question"; label: string; prompt: string }
  | { kind: "compare"; label: string; moveIds: string[] }
  | { kind: "show"; label: string; tab: AdvisorTab; target: AdvisorTarget | null };   // 欄を切り替えるだけ。LLM を呼ばない
export const acceptChoices: (raw: unknown, knownMoves: ReadonlySet<string>, fallback: Choice[]) => Choice[];  // 2〜4 個
export const defaultChoices: (tab: AdvisorTab, target: AdvisorTarget | null) => Choice[];                      // 2 個以上

export type ConversationStep =
  | { kind: "assistant"; text: string; toolCalls: WireToolCall[] }
  | { kind: "tool"; callId: string; name: string; content: string; revision: number };
/** tool に対応しないモデルへ添える、今の盤面の答え */
export interface BoardSnapshot { analysis: BoardAnalysis; strategy: Strategy; candidates: Candidate[]; board: BoardView }
export interface ChatTurn {
  id: number; revision: number; question: string; contextLabel: string;
  steps: ConversationStep[];           // assistant の発言と tool の結果。tool の結果は revision を持つ
  text: string; choices: Choice[]; comparison: ComparedMove[] | null; moves: Record<string, ProposedMove>;
  status: "streaming" | "done" | "error" | "stopped"; error: string | null;
  boardChanged: boolean;               // 返答の途中で盤面が変わった
}
interface ChatState {
  turns: ChatTurn[]; totalTokens: number;
  send(question: string): Promise<void>; choose(choice: Choice): Promise<void>; stop(): void; clear(): void;
}
export const buildWireMessages: (turns: ChatTurn[], revision: number, toolSupport: boolean, snapshot: BoardSnapshot | null) => WireMessage[];
```

決まり:
- tool の説明と引数の形は `tools.ts` に置く。`compare_moves` の手は、`move_id` か、`kind`・`unit`・`to`・`target` などの項目で受け取り、確かめるのはエンジンに任せる。
- tool を呼ぶ前に `canQueryEngine` を見る。偽なら `{"error":{"code":"enemy_turn","message":"敵の手番中か決着後なので、盤面を調べられません"}}` を返す。引数が JSON でなければ `invalid_request` を返す。
- `view.ts` は、`threat_cells` と `planned_completion_turn` を除き、兵種の日本語名と、部隊・拠点の一覧を足す。
- 古い `revision` の tool の結果は「（古い盤面の結果なので省略しました）」に置き換える。tool の呼び出しと結果の対は崩さない。
- 質問の前に「見ている欄: 戦略」「対象: 取る拠点 1 工場 (3,10) [[base:3,10]]」を添える。候補なら `move_id` も添える。
- tool に対応しないモデルでは、分析、戦略、候補を最後の質問にだけ添え、`tools` を送らない。選択肢は `defaultChoices` を使う。
- 7 回目は `tool_choice: "none"` で答えさせる。返答が選択肢の tool だけを呼び、本文があれば、そこで終える。
- `gameEpoch` が変わったら、通信を止めて `clear` する。
- `prompt.ts` には、設計書 7.5 の 11 項目、戦闘ルール 3 点、この計画の「決めたこと」6 の書式、7.8 の見立ての扱いを入れる。

- [ ] **Step 1: 失敗するテストを書く** — `streamChat` とエンジンを差し替える。
  ```ts
  it("tool の結果を渡して続きを答えさせる", () => {});
  it("6 往復を超えたら、tool を使わせずに答えさせる", () => {});
  it("敵の手番中の tool は、エンジンを呼ばずに断る", () => {});
  it("壊れた引数は、tool のエラーとして LLM に返す", () => {});
  it("返答の途中で盤面が変わると boardChanged になる", () => {});
  it("返答の途中でロードすると、通信を止め、会話を空にする", () => {});
  it("新しい盤面では、古い tool の結果を送らない", () => {});
  it("tool に対応しないモデルには、盤面の情報を最後の質問にだけ添える", () => {});
  it("知らない move_id の選択肢を捨て、2 個に満たなければ定型で補う", () => {});
  it("選択肢を出す tool だけなら、LLM をもう一度呼ばない", () => {});
  it("欄の切り替え、対象の選択、表示の選択肢では、LLM を呼ばない", () => {});
  it("LLM へ送る tool に、手を実行するものがない", () => {});
  it("システムプロンプトに、設計書 7.5 の必須の項目が入っている", () => {});
  ```
- [ ] **Step 2: 失敗を確かめる** → **Step 3: 実装する** → **Step 4: 通ることを確かめる** — `pnpm -C web test`
- [ ] **Step 5: コミット** — `feat(advisor): LLM が助言の問い合わせを使って答える会話を組み立てる (Refs #34)`

---

### Task 9: 会話の欄とマップの連動

**Files:** Create `llm/reply.ts`(+test), `overlay/refs.ts`(+test), `components/ChatPanel/`(+test)。Modify `AdvisorSidebar`, `advisorStore.ts`

**Interfaces:** Produces
```ts
export type Ref = { kind: "unit"; id: string } | { kind: "base"; at: Cell } | { kind: "move"; id: string };
export type ReplySegment = { kind: "text"; text: string } | { kind: "ref"; ref: Ref; label: string };
export interface ReplyBlock { voice: "answer" | "opinion"; segments: ReplySegment[] }
export interface RefSource { units: UnitData[]; properties: PropertyData[]; moves: Record<string, ProposedMove> }
export const parseReply: (text: string, source: RefSource, streaming: boolean) => ReplyBlock[];
export const refsOverlay: (refs: Ref[], source: RefSource) => OverlayModel;
// advisorStore に加える
replyRefs: Ref[]; touchedRef: Ref | null; chatFolded: boolean; chatHeight: number;   // 高さは 150px から窓の 70% まで。既定 318px
```

決まり:
- 知らない ID は「（不明な参照）」という文字にし、強調しない。届いている途中の、閉じていない `[[` と `<opinion` は、出さずに待つ。最後まで閉じなければ、そのままの文字で出す。
- 返答が終わったら、触れた場所を今の欄の表示に重ね、見えていないときだけ `revealCells` で動かす。欄は切り替えない。札に触れている間は、その札だけを重ねる。
- 見立てのかたまりには「LLM の見立て（V4 の戦略とは別の意見です）」と見出しを付け、枠の線の種類も変える。
- 入力欄の上に、添える対象を出し、「×」で外せるようにする。
- 返答の下に、選択肢、比べた手の表（`CompareTable`）、その返答が触れた手の `DecisionRecord` を置く。
- 使用トークンの累計、「止める」ボタン、「盤面が変わりました」の表示を付ける。返答を待つ間も、盤面の操作は止めない。
- LLM が未設定なら、入力欄の代わりに、設定への案内を出す。
- 境目はドラッグと上下の矢印キーで動かせる。会話だけをたためる。
- Enter で送り、Shift+Enter で改行する。変換中（`isComposing`）の Enter では送らない。

- [ ] **Step 1: 失敗するテストを書く**
  ```ts
  it("ID を、兵種と座標の付いた札にする", () => {});
  it("知らない ID と、別の盤面の手の ID は札にしない", () => {});
  it("届いている途中の [[uni は出さない", () => {});
  it("見立てを V4 の説明と分ける", () => {});
  it("返答に含まれる <img onerror> は、文字として出る", () => {});
  it("返答が終わっても、見ている欄は変わらない", () => {});
  it("欄を切り替えても、サイドバーを閉じて開いても、会話が残る", () => {});
  it("対象の × を押すと、質問に対象を添えない", () => {});
  it("未設定のときは案内を出し、ほかの欄は使える", () => {});
  it("変換中の Enter では送らない", () => {});
  ```
- [ ] **Step 2: 失敗を確かめる** → **Step 3: 実装する** → **Step 4: 通ることを確かめる** — `pnpm -C web test` と `pnpm -C web build`
- [ ] **Step 5: コミット** — `feat(advisor): 会話の返答とマップの強調を連動させる (Refs #34)`

---

### Task 10: 確認の準備とブラウザでの確認

**Files:** Create `scripts/advisor_scenes.mjs`, `docs/07-project-management/plans/advisor-sidebar-34/README.md`（確認の手順書）、`.../scenes/01.sav`〜`10.sav`。Modify `docs/07-project-management/ROADMAP.md`（#34 の状態）

**10 場面**（条件に合う盤面を、V4 同士の対局から `advisor_scenes.mjs` が探す）

| # | 条件 | 確かめること |
|---|---|---|
| 1 | 詳しい理由のある直接攻撃 | 決め手を記録どおりに話す |
| 2 | 間接部隊の射撃 | 反撃がない理由を話し、撃破と言いすぎない |
| 3 | 次点との総合点の差が小さい手 | 僅差だったと話す |
| 4 | 基本の理由だけの手（輸送、補給、退避） | 比べて選んだかのように話さない |
| 5 | 規則で決まった手 | その規則を理由として話す |
| 6 | 小規模マップの占領 | 占領の進みと手番数が画面と同じ |
| 7 | 生産 | どの作戦の、どの役割のためかを話す |
| 8 | 乱数しだいの撃破 | 確実とは言わない |
| 9 | 島マップの戦略 | V4 の計画にない拠点を「V4 が狙っている」と言わない |
| 10 | 倒されそうな部隊が 3 つ以上 | 見積もりと言い、全員に集中攻撃される前提で話さない |

- [ ] **Step 1: 場面を作る** — セーブには V4 の計画が入らないので、書き出したセーブを新しいエンジンに読み込んでから、P1 の候補、分析、戦略が条件に合うことを確かめる。合わなければ別の盤面を探す。手順書には、場面ごとに「読み込むファイル、聞くこと、エンジンの記録（1 番目の手、短い理由、決め手）、正しい説明の条件、結果の記入欄」を書く。
  Run: `node scripts/advisor_scenes.mjs`　Expected: 10 場面すべてで条件に合い、`.sav` が 10 個できる
- [ ] **Step 2: 手順書に、実際のキーでの確認を書く** — OpenAI、OpenRouter、Vercel AI Gateway のうち 2 つ以上について、設定、接続テスト、説明、選択肢、自由入力、自分の案との比較、tool 非対応のモデル、キーの誤り、モデルの誤り、途中で止める、の順に手順と期待する結果を書く。この確認はプロジェクトオーナーが行い、済むまで PR をマージしない。
- [ ] **Step 3: 偽の接続先でブラウザを動かす** — `.tmp/issue34/fake_llm.mjs`（`http://127.0.0.1` で Chat Completions 互換のストリームを返す。追跡しない）を立て、手元の Chrome で受け入れ条件を 1 つずつ確かめ、画像を撮る。スクエアとヘックス、1200x800 と 375x667 の両方で見る。応答を 10 秒遅らせ、その間に部隊を動かせることも確かめる。
- [ ] **Step 4: 送信先を確かめる** — ブラウザの通信の記録で、キーを含む通信の送り先が、指定した接続先だけであることを確かめる。
- [ ] **Step 5: 全体の確認** — `cargo test`、`cargo clippy --all-targets --all-features -- -D warnings`、`cargo fmt --all -- --check`、`pnpm -C web test`、`pnpm -C web lint`、`pnpm -C web build` が成功
- [ ] **Step 6: コミット** — `docs(advisor): 助言サイドバーの確認の手順書と 10 場面のセーブを追加する (Refs #34)`
- [ ] **Step 7: PR の説明の下書き** — 受け入れ条件ごとの結果を `.tmp/issue34/pr-34.md` にまとめる。オーナーが行う確認（実際のキー、10 場面）は「未実施」と書く。

## 受け入れ条件との対応

| 受け入れ条件（Issue #34） | タスク |
|---|---|
| LLM が未設定でも見られる | 3、4、5、9 |
| 8.2 の表のとおりマップに表示 | 3、4、5、9 |
| 行や札に触れると強調 | 3、4、5、9 |
| 10 段階の HP を大きく、G を小さく | 3 |
| 開閉で強調が消え、開き直すと戻る | 2、9 |
| 会話がどの欄でも続く | 9 |
| 対象が質問に添えられる | 8、9 |
| 戦略の説明と「LLM の見立て」の区別 | 8、9、10 |
| 2 つ以上の接続先で会話できる | 7、10（オーナー） |
| 説明、選択肢、自由入力、自分の案との比較 | 8、9、10 |
| tool 非対応のモデル | 7、8 |
| 応答待ちの間も操作できる | 9、10 |
| エラーの区別 | 7、9 |
| キーがセーブに入らず、ほかへ送られない | 6、7、10 |
| 10 場面の確認 | 10（オーナー） |
