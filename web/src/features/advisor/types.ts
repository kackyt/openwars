/**
 * @file types.ts
 * @description 助言の問い合わせの答えの型。
 * 項目名は、engine/src/advisor が JSON に書き出すもの（snake_case）のまま使います。
 */

/** マップ上のマス */
export interface Cell {
  x: number;
  y: number;
}

/** 1 手。部隊の手は「`to` へ移動して行動する」で 1 つ */
export type ProposedMove =
  | { kind: "wait" | "capture"; unit: string; to: Cell }
  | { kind: "attack" | "supply" | "merge"; unit: string; to: Cell; target: string }
  | { kind: "load"; unit: string; to: Cell; transport: string }
  | { kind: "drop"; unit: string; to: Cell; cargo: string; drop_to: Cell }
  | { kind: "produce"; site: Cell; unit_type: string }
  | { kind: "end_turn" };

/** 比べる手。前の答えの番号か、手そのもの */
export type MoveInput = { move_id: string } | ProposedMove;

/** V4 の計画にある項目。計画がなければ、ないことを note で伝える */
export type Planned<T> = { status: "planned"; value: T } | { status: "none"; note: string };

// ---- 事実 ----

/** HP。計算に使う値（0〜100）と、画面と同じ表示用の値（0〜10） */
export interface HpValue {
  raw: number;
  display: number;
}

/** HP の変化。after_min は一番多く減ったとき、after_max は一番少なく減ったときに残る HP */
export interface HpChange {
  before: HpValue;
  after_min: HpValue;
  after_expected: HpValue;
  after_max: HpValue;
}

export type KillChance = "certain" | "possible" | "impossible";
export type CounterStatus = "received" | "indirect_attack" | "cannot_counter";

export interface CombatFacts {
  enemy: HpChange;
  own: HpChange;
  kill: KillChance;
  counter: CounterStatus;
  dealt_value: number;
  received_value: number;
}

export interface CaptureFacts {
  repair: boolean;
  points_before: number;
  points_after: number;
  turns_to_complete: number;
}

export interface ProductionFacts {
  cost: number;
  funds_after: number;
}

/** この手を打って手番を終えたときの、次の敵手番の危険の見積もり */
export interface Exposure {
  attackers: number;
  attackers_to_kill: number | null;
  hardest_hit: HpChange;
  predicted_loss: boolean;
}

export interface MoveFacts {
  combat: CombatFacts | null;
  capture: CaptureFacts | null;
  production: ProductionFacts | null;
  defense_bonus: number | null;
  exposure: Exposure | null;
}

export type IllegalMove =
  | "not_your_unit"
  | "unknown_unit"
  | "already_acted"
  | "out_of_move_range"
  | "out_of_attack_range"
  | "indirect_after_move"
  | "not_capturable"
  | "invalid_partner"
  | "facility_unavailable"
  | "unit_not_producible"
  | "insufficient_funds";

// ---- 判断の理由 ----

export interface ComparedKey {
  name: string;
  value: number;
  better: "higher" | "lower";
  text: string | null;
}

export interface ComparedOption {
  relation: "first" | "same_unit" | "other_unit" | "other_type" | "other_site" | "without_it";
  label: string;
  move: ProposedMove | null;
  follow_up: string | null;
  keys: ComparedKey[];
  parts: { name: string; value: number }[];
}

export type DecidedBy =
  | { kind: "only_option" }
  | { kind: "key"; name: string; chosen: number; runner_up: number }
  | { kind: "tie"; rule: string }
  | { kind: "rule"; rule: string };

export interface DetailReason {
  options: ComparedOption[];
  decided_by: DecidedBy;
  need: {
    role: string;
    missing: number;
    /** 占領枠の購入前に観測した需要。対象の一覧と個別の行き先は別。 */
    capture?: {
      targets: Cell[];
      mission_target: Cell | null;
      committed: number;
      requested: number;
      effective: number;
      filled_before: number;
    };
  } | null;
}

export interface MissionReason {
  kind: string;
  phase: string;
  target: Cell | null;
}

export interface OperationReason {
  purpose: string;
  anchor: Cell;
  /** 首都の攻略では勝利予定の手番と同じ値になるので、画面にも LLM にも出さない */
  planned_completion_turn: number | null;
  continued: boolean;
}

export interface ProductionReason {
  operation: string;
  slot: string;
  /** 何をする部隊か。「〜ため」「〜部隊」と続けられる */
  aim: string;
  /** 戦闘部隊が入る計画で倒そうとしている敵の兵種。分からなければ空 */
  targets: string[];
  anchor: Cell;
}

export interface DecisionReason {
  recorded: boolean;
  detail_recorded: boolean;
  layer: string | null;
  priority: string | null;
  score: number | null;
  mission: MissionReason | null;
  operation: OperationReason | null;
  production: ProductionReason | null;
  summary: string;
  detail: DetailReason | null;
  detail_summary: string;
}

// ---- 候補と比較 ----

export interface Candidate {
  move_id: string;
  label: string;
  move: ProposedMove;
  /** 1 が V4 の提案 */
  rank: number;
  facts: MoveFacts;
  reason: DecisionReason | null;
  score: number | null;
}

export interface ComparedMove {
  move_id: string | null;
  label: string;
  facts: MoveFacts | null;
  illegal: IllegalMove | null;
  candidate_rank: number | null;
}

// ---- 盤面分析 ----

export interface SideStanding {
  player: number;
  income: number;
  properties: number;
  army_value: number;
  zoc_area: number;
  value_dealt: number;
  value_received: number;
}

export interface UnitThreatView {
  unit: string;
  at: Cell;
  attackers: string[];
  attackers_to_kill: number | null;
  hardest_hit: HpChange;
  predicted_loss: boolean;
}

export interface ThreatCell extends Cell {
  attackers: number;
}

export interface PropertyThreatView {
  at: Cell;
  terrain: string;
  by: string;
  turns: number;
}

export interface Opportunity {
  move: ProposedMove;
  label: string;
  kill: KillChance | null;
}

export interface BoardAnalysis {
  own: SideStanding;
  enemy: SideStanding;
  /** V4 の評価点と内訳。勝率ではない */
  v4_score: Record<string, number>;
  unit_threats: UnitThreatView[];
  /** 全退避先に移った配置で新たに倒されそうな味方の ID */
  new_losses_after_retreats: string[];
  /** 今の盤面から 1 手ずつ確認した、敵の攻撃が届かない退避先 */
  retreats: { move_id: string; label: string; move: ProposedMove & { kind: "wait" } }[];
  threat_cells: ThreatCell[];
  property_threats: PropertyThreatView[];
  kills: Opportunity[];
  captures: Opportunity[];
  assumptions: string[];
}

// ---- 戦略 ----

export interface CaptureTime {
  turns: number;
  unit: string;
}

export interface AssignedUnit {
  unit: string;
  unit_type: string;
  at: Cell;
  role: string;
}

export interface CaptureTarget {
  at: Cell;
  terrain: string;
  owner: number | null;
  operation: number | null;
  /** 取ると何が有利になるか。大きいものから */
  reasons: string[];
  /** 今この拠点に乗っている敵。占領の前に倒す必要がある */
  held_by: { unit: string; unit_type: string } | null;
  income: number;
  units: AssignedUnit[];
  own: CaptureTime | null;
  enemy: CaptureTime | null;
}

export interface DefenseTarget {
  at: Cell;
  terrain: string;
  operation: number | null;
  /** 取られると何が不利になるか。大きいものから */
  reasons: string[];
  units: AssignedUnit[];
  enemy: CaptureTime;
  /** 次にこの拠点を取りに来る敵の占領役の数 */
  attackers: number;
  income: number;
  production_site: boolean;
}

export interface VictoryPlan {
  route: string;
  capital: Cell | null;
  stage: string | null;
  blocked: string | null;
}

/** これから取りに行く拠点 */
export interface Prize {
  at: Cell;
  terrain: string;
  /** 取ると何が有利になるか。ルールから分かることしかなければ null */
  reason: string | null;
}

/** どこを攻めればよいか。strike は攻める場所、advance は攻撃が届く敵がいないときに向かう拠点（なければ null） */
export type AttackAdvice =
  | { status: "strike"; value: AttackPlan }
  | { status: "advance"; value: Prize | null }
  | { status: "done" };

/** この手番に攻める場所 */
export interface AttackPlan {
  /** 中心にいる敵のマス */
  at: Cell;
  /** 呼び名に使う、近くの拠点 */
  landmark: { at: Cell; terrain: string } | null;
  radius: number;
  /** だれが、どこから、どの敵を攻撃するか */
  strikes: { unit: string; unit_type: string; to: Cell; target: string }[];
  /** 攻撃する敵。defeated は、全員で攻撃すると倒せる見込みか */
  targets: { unit: string; unit_type: string; at: Cell; defeated: boolean }[];
  /** 与える損害と、反撃で受ける損害の見込み（G） */
  dealt: number;
  received: number;
  /** 範囲にいる部隊（自軍は攻撃に加わる部隊も含む）の、費用 × HP の合計（G） */
  own: number;
  enemy: number;
  /** ここで敵を減らすと取りに行ける拠点 */
  prize: Prize | null;
}

export interface Shortfall {
  transport_slots: number;
  transport: string | null;
  capturers: number;
  ground_combat: number;
  combat: number;
  budget: number;
}

export interface OperationView {
  id: number;
  purpose: string;
  anchor: Cell;
  stage: string;
  decision: string | null;
  reason: string | null;
  continued: boolean;
  turns_to_complete: number | null;
  blocked: string | null;
  assigned: { transports: number; capturers: number; combat: number };
  shortfall: Shortfall | null;
  later_targets: Cell[];
}

export interface OperationRef {
  id: number;
  purpose: string;
  anchor: Cell;
}

export interface PlanChanges {
  added: OperationRef[];
  finished: OperationRef[];
  dropped: OperationRef[];
  retargeted: { id: number; purpose: string; from: Cell; to: Cell }[];
}

export interface Purchase {
  move: ProposedMove;
  label: string;
  cost: number;
  purpose: ProductionReason | null;
}

export interface LaterPurchase {
  turns_ahead: number;
  site: Cell;
  unit_type: string;
  label: string;
  cost: number;
  operation: string;
  anchor: Cell;
}

export interface ProductionPlan {
  basis: "final" | "estimate";
  now: Purchase[];
  later: Planned<LaterPurchase[]>;
  saving: { amount: number; unit_types: string[] } | null;
  funds_left: number;
  unfilled: { operation: string; anchor: Cell; slot: string; amount: number; reason: string }[];
}

/** 局地戦の単位になる地域と、そこにいる両軍の戦力。地域どうしは重なる */
export interface Region {
  at: Cell;
  cells: Cell[];
  /** 部隊の費用 × HP の合計（G） */
  own: number;
  enemy: number;
  /** 一覧に最初から出す */
  featured: boolean;
}

/** 首都攻略の進路。周辺の実数と進路全体の比較を分ける。 */
export interface RouteView {
  at: Cell;
  landmark: string;
  radius: number;
  own_units: number;
  enemy_units: number;
  local_balance: string;
  short_of_force: boolean;
  best_capture_opportunity: boolean;
  highest_demand: boolean;
  main_effort: boolean;
  reinforce_for: string | null;
}

export interface Strategy {
  /** 複数の陸路がないときは空。旧版の WASM では未定義。 */
  routes?: RouteView[];
  /** 地域に対応する前にビルドした WASM の答えには、ない */
  regions?: Region[];
  /** どこを攻めればよいか。1 か所だけ答える */
  attack: AttackAdvice;
  victory: Planned<VictoryPlan>;
  operations: Planned<OperationView[]>;
  /** 取ると特に有利になる拠点。重要な順に 3 か所まで */
  captures: Planned<CaptureTarget[]>;
  /** 取られると特に不利になる拠点。重要な順に 3 か所まで */
  defenses: Planned<DefenseTarget[]>;
  /** 部隊を向かわせている拠点。上の一覧に挙げない拠点も含む */
  assignments: { unit: string; at: Cell; role: string }[];
  hold_line: Planned<{ cells: Cell[]; needed: Cell[] }>;
  production: Planned<ProductionPlan>;
  changes: Planned<PlanChanges>;
  assumptions: string[];
}

// ---- エラー ----

export type AdvisorErrorCode =
  | "stale_board"
  | "game_over"
  | "out_of_sync"
  | "unknown_move"
  | "no_proposal"
  | "illegal_move"
  | "invalid_request";
