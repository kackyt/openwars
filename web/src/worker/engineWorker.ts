import * as Comlink from "comlink";
import type { PropertyData, TurnInfo, UnitData } from "../types/game";
import {
  type LoadedPlayerAiVersionsDto,
  normalizeLoadedPlayerAiVersions,
  PLAYER_IDS,
  type WorkerPlayerAiVersionsDto,
} from "../types/player";
import { default as initWasm, WasmEngine } from "../wasm/engine.js";
import wasmUrl from "../wasm/engine_bg.wasm?url";

/**
 * @class EngineWorker
 * @description Web Worker 内で WASM ゲームエンジンをインスタンス化・実行し、
 * メインスレッド（Zustandストア）との通信を中継するクラスです。
 * データの受け渡しは JSON 文字列にシリアライズして行われます。
 */
export class EngineWorker {
  private engine: WasmEngine | null = null;

  /**
   * Wasm ゲームエンジンを初期化します。
   * @param mapName マップ名
   * @param topology グリッド形式
   * @param aiVersions プレイヤーごとのAIバージョン
   */
  async init(
    mapName: string,
    topology: string,
    aiVersions: WorkerPlayerAiVersionsDto,
  ): Promise<void> {
    await initWasm(wasmUrl);
    this.engine = new WasmEngine(mapName, topology);
    await this.applyPlayerAiVersions(aiVersions);
  }

  /** プレイヤーごとのAIバージョンをWasmへ反映します。 */
  async applyPlayerAiVersions(aiVersions: WorkerPlayerAiVersionsDto): Promise<void> {
    if (!this.engine) throw new Error("Engine not initialized");
    for (const playerId of PLAYER_IDS) {
      this.engine.set_player_ai_version(playerId, aiVersions[playerId]);
    }
  }

  /** セーブデータから復元されたAIバージョンを取得します。 */
  async getPlayerAiVersions(): Promise<LoadedPlayerAiVersionsDto> {
    if (!this.engine) throw new Error("Engine not initialized");
    const jsonStr = this.engine.get_player_ai_versions();
    return JSON.parse(jsonStr as string) as LoadedPlayerAiVersionsDto;
  }

  /**
   * 旧セーブのV2をV3へ正規化し、選択可能なバージョンだけをWasmへ再設定します。
   */
  async reapplyNormalizedPlayerAiVersions(): Promise<WorkerPlayerAiVersionsDto> {
    const normalizedVersions = normalizeLoadedPlayerAiVersions(await this.getPlayerAiVersions());
    await this.applyPlayerAiVersions(normalizedVersions);
    return normalizedVersions;
  }

  /**
   * 現在のマップセル配置を取得します。
   */
  async getMap(): Promise<string[][]> {
    if (!this.engine) throw new Error("Engine not initialized");
    // wasm-bindgen が生成するコード上、戻り値が unknown になり得るため string として型アサーションを行っています。
    const jsonStr = this.engine.get_map();
    return JSON.parse(jsonStr as string);
  }

  /**
   * 現在の全ユニットデータを取得します。
   */
  async getUnits(): Promise<UnitData[]> {
    if (!this.engine) throw new Error("Engine not initialized");
    const jsonStr = this.engine.get_units();
    return JSON.parse(jsonStr as string);
  }

  /**
   * 現在のターンとフェーズの情報を取得します。
   */
  async getTurnInfo(): Promise<TurnInfo | null> {
    if (!this.engine) throw new Error("Engine not initialized");
    const jsonStr = this.engine.get_turn_info();
    return JSON.parse(jsonStr as string);
  }

  /**
   * 現在のプロパティ（都市・首都など施設）のデータを取得します。
   */
  async getProperties(): Promise<PropertyData[]> {
    if (!this.engine) throw new Error("Engine not initialized");
    const jsonStr = this.engine.get_properties();
    return JSON.parse(jsonStr as string);
  }

  /**
   * 地形ディフェンスなどの地形定義情報を取得します。
   */
  async getTerrainDefs(): Promise<Record<string, number>> {
    if (!this.engine) throw new Error("Engine not initialized");
    const jsonStr = this.engine.get_terrain_defs();
    return JSON.parse(jsonStr as string);
  }

  /**
   * AIの思考を実行し、行動結果（行動したか、撃破されたユニットがあるか）を取得します。
   */
  async executeAiTurn(): Promise<{ acted: boolean; destroyed: string[] }> {
    if (!this.engine) throw new Error("Engine not initialized");
    const jsonStr = this.engine.execute_ai_turn();
    return JSON.parse(jsonStr as string);
  }

  /**
   * ユニットの移動可能範囲セル一覧を取得します。
   * @param unitId ユニットID
   */
  async getReachableCells(unitId: string): Promise<{ x: number; y: number }[]> {
    if (!this.engine) throw new Error("Engine not initialized");
    const jsonStr = this.engine.get_reachable_cells(unitId);
    return JSON.parse(jsonStr as string);
  }

  /**
   * 現在のプレイヤーが指定ユニットを選択できるかを取得します。
   */
  async isUnitSelectable(unitId: string): Promise<boolean> {
    if (!this.engine) throw new Error("Engine not initialized");
    return this.engine.is_unit_selectable(unitId);
  }

  /**
   * 指定ユニットが新たな移動先を選択できるかを取得します。
   */
  async canUnitMove(unitId: string): Promise<boolean> {
    if (!this.engine) throw new Error("Engine not initialized");
    return this.engine.can_unit_move(unitId);
  }

  /**
   * ユニットが目的地に移動した後に実行可能なアクション一覧を取得します。
   * @param unitId ユニットID
   * @param destX 目的地X
   * @param destY 目的地Y
   */
  async getAvailableActions(unitId: string, destX: number, destY: number): Promise<string[]> {
    if (!this.engine) throw new Error("Engine not initialized");
    const jsonStr = this.engine.get_available_actions(unitId, destX, destY);
    return JSON.parse(jsonStr as string);
  }

  /**
   * 指定位置のユニットが攻撃可能なターゲット一覧を取得します。
   * @param unitId ユニットID
   * @param destX 移動先X
   * @param destY 移動先Y
   */
  async getAttackableTargets(
    unitId: string,
    destX: number,
    destY: number,
  ): Promise<{ id: string; x: number; y: number }[]> {
    if (!this.engine) throw new Error("Engine not initialized");
    const jsonStr = this.engine.get_attackable_targets(unitId, destX, destY);
    return JSON.parse(jsonStr as string);
  }

  /**
   * 指定位置の補給輸送車が補給可能なターゲット一覧を取得します。
   * @param unitId 補給者ユニットID
   * @param destX 移動先X
   * @param destY 移動先Y
   */
  async getSuppliableTargets(
    unitId: string,
    destX: number,
    destY: number,
  ): Promise<{ id: string; x: number; y: number }[]> {
    if (!this.engine) throw new Error("Engine not initialized");
    const jsonStr = this.engine.get_suppliable_targets(unitId, destX, destY);
    return JSON.parse(jsonStr as string);
  }

  /**
   * 指定座標の拠点で生産可能なユニット種別一覧を取得します。
   * @param x 拠点座標X
   * @param y 拠点座標Y
   */
  async getProducibleUnits(
    x: number,
    y: number,
  ): Promise<{ type: string; name: string; cost: number }[]> {
    if (!this.engine) throw new Error("Engine not initialized");
    const jsonStr = this.engine.get_producible_units(x, y);
    return JSON.parse(jsonStr as string);
  }

  /**
   * ユニット移動コマンドを送信します。
   * @param unitId ユニットID
   * @param destX 目的地X
   * @param destY 目的地Y
   */
  async submitMoveCommand(unitId: string, destX: number, destY: number): Promise<void> {
    if (!this.engine) throw new Error("Engine not initialized");
    this.engine.submit_move_command(unitId, destX, destY);
  }

  /**
   * ユニット待機コマンドを送信します。
   * @param unitId ユニットID
   */
  async submitWaitCommand(unitId: string): Promise<void> {
    if (!this.engine) throw new Error("Engine not initialized");
    this.engine.submit_wait_command(unitId);
  }

  /**
   * ユニット攻撃コマンドを送信します。
   * @param unitId 攻撃側ユニットID
   * @param targetId 防御側ユニットID
   * @returns 撃破されたユニットのIDリスト
   */
  async submitAttackCommand(unitId: string, targetId: string): Promise<string[]> {
    if (!this.engine) throw new Error("Engine not initialized");
    const jsonStr = this.engine.submit_attack_command(unitId, targetId);
    return JSON.parse(jsonStr as string);
  }

  /**
   * 補給輸送車から指定ユニットへの補給コマンドを送信します。
   * @param supplierId 補給輸送車ID
   * @param targetId 補給対象ユニットID
   */
  async submitSupplyCommand(supplierId: string, targetId: string): Promise<void> {
    if (!this.engine) throw new Error("Engine not initialized");
    this.engine.submit_supply_command(supplierId, targetId);
  }

  /**
   * 施設占領コマンドを送信します。
   * @param unitId 占領を実行するユニットID
   */
  async submitCaptureCommand(unitId: string): Promise<void> {
    if (!this.engine) throw new Error("Engine not initialized");
    this.engine.submit_capture_command(unitId);
  }

  /**
   * 施設修復コマンドを送信します。
   * @param unitId 修復を実行するユニットID
   */
  async submitRepairCommand(unitId: string): Promise<void> {
    if (!this.engine) throw new Error("Engine not initialized");
    this.engine.submit_repair_command(unitId);
  }

  /**
   * ユニット積載コマンドを送信します。
   * @param unitId 搭載するユニットID
   * @param targetId 搭載先（輸送船等）のユニットID
   */
  async submitLoadCommand(unitId: string, targetId: string): Promise<void> {
    if (!this.engine) throw new Error("Engine not initialized");
    this.engine.submit_load_command(unitId, targetId);
  }

  /**
   * ユニット生産コマンドを送信します。
   * @param unitType 生産するユニット種別
   * @param x 生産座標X
   * @param y 生産座標Y
   */
  async submitProduceCommand(unitType: string, x: number, y: number): Promise<void> {
    if (!this.engine) throw new Error("Engine not initialized");
    this.engine.submit_produce_command(unitType, x, y);
  }

  /**
   * 輸送ユニットに積載されているユニット一覧を取得します。
   * @param transportId 輸送ユニットID
   */
  async getLoadedUnits(transportId: string): Promise<{ id: string; type: string }[]> {
    if (!this.engine) throw new Error("Engine not initialized");
    const jsonStr = this.engine.get_loaded_units(transportId);
    return JSON.parse(jsonStr as string);
  }

  /**
   * 指定積載ユニットを降ろせるマスの一覧を取得します。
   * @param transportId 輸送ユニットID
   * @param cargoId 降車対象のユニットID
   */
  async getDroppableTiles(
    transportId: string,
    cargoId: string,
  ): Promise<{ x: number; y: number }[]> {
    if (!this.engine) throw new Error("Engine not initialized");
    const jsonStr = this.engine.get_droppable_tiles(transportId, cargoId);
    return JSON.parse(jsonStr as string);
  }

  /**
   * 降車コマンドを送信します。
   * @param transportId 輸送ユニットID
   * @param cargoId 降車ユニットID
   * @param targetX 降車先X座標
   * @param targetY 降車先Y座標
   */
  async submitUnloadCommand(
    transportId: string,
    cargoId: string,
    targetX: number,
    targetY: number,
  ): Promise<void> {
    if (!this.engine) throw new Error("Engine not initialized");
    this.engine.submit_unload_command(transportId, cargoId, targetX, targetY);
  }

  /**
   * ユニット合流コマンドを送信します。
   * @param unitId 合流元ユニットID
   * @param targetId 合流先ユニットID
   */
  async submitMergeCommand(unitId: string, targetId: string): Promise<void> {
    if (!this.engine) throw new Error("Engine not initialized");
    this.engine.submit_merge_command(unitId, targetId);
  }

  /**
   * プレイヤーのターンを終了させます。
   */
  async endTurn(): Promise<void> {
    if (!this.engine) throw new Error("Engine not initialized");
    this.engine.submit_end_turn_command();
  }

  /**
   * ゲームオーバー状態になっているかチェックします。
   * @returns 勝者プレイヤー番号、または引き分け情報
   */
  async checkGameOver(): Promise<{ winner: number } | { draw: boolean } | null> {
    if (!this.engine) throw new Error("Engine not initialized");
    const jsonStr = this.engine.check_game_over();
    return JSON.parse(jsonStr as string);
  }

  // 助言。advisorExecute のほかは問い合わせだけで、対局の盤面は変わらない。
  // 断られた理由（error）も答えのまま返す。例外は Worker の境目で型を失うため、画面側で例外に直す。

  /** 手番の軍から見た今の盤面の分析を取得します。 */
  async advisorAnalyze(): Promise<unknown> {
    if (!this.engine) throw new Error("Engine not initialized");
    return JSON.parse(this.engine.advisor_analyze());
  }

  /** V4 の数手番先までの方針を取得します。 */
  async advisorStrategy(): Promise<unknown> {
    if (!this.engine) throw new Error("Engine not initialized");
    return JSON.parse(this.engine.advisor_strategy());
  }

  /**
   * 勧める手の候補を取得します。1 番目が V4 の提案です。
   * @param limit 候補の件数
   */
  async advisorCandidates(limit: number): Promise<unknown> {
    if (!this.engine) throw new Error("Engine not initialized");
    return JSON.parse(this.engine.advisor_candidates(limit));
  }

  /**
   * 手を同じ項目で並べて比べます。
   * @param moves 比べる手。形はエンジンが確かめる
   */
  async advisorCompare(moves: unknown[]): Promise<unknown> {
    if (!this.engine) throw new Error("Engine not initialized");
    return JSON.parse(this.engine.advisor_compare(JSON.stringify(moves)));
  }

  /**
   * 手を実行します。盤面の版が違うか、合法でなければ、何も動かさずに断ります。
   * 呼ぶのは、プレイヤーが実行を許可したときだけです。
   * @param request 手と、その手を見たときの盤面の版。形はエンジンが確かめる
   */
  async advisorExecute(request: unknown): Promise<unknown> {
    if (!this.engine) throw new Error("Engine not initialized");
    return JSON.parse(this.engine.advisor_execute(JSON.stringify(request)));
  }

  /**
   * 兵種の性能と相性を取得します。
   * @param request 調べる兵種と、相性を知りたい相手。形はエンジンが確かめる
   */
  async advisorUnits(request: unknown): Promise<unknown> {
    if (!this.engine) throw new Error("Engine not initialized");
    return JSON.parse(this.engine.advisor_units(JSON.stringify(request)));
  }

  /**
   * ゲームデータをエクスポートします。
   */
  async exportSaveData(mapName: string): Promise<string> {
    if (!this.engine) throw new Error("Engine not initialized");
    return this.engine.export_save_data(mapName);
  }

  /**
   * ゲームデータをインポートします。
   */
  async importSaveData(saveStr: string): Promise<void> {
    if (!this.engine) throw new Error("Engine not initialized");
    this.engine.import_save_data(saveStr);
  }
}

Comlink.expose(EngineWorker);
