import { Application, useApplication } from "@pixi/react";
import { type FederatedPointerEvent, Texture } from "pixi.js";
import { type ReactNode, useEffect, useLayoutEffect, useRef, useState } from "react";
import { PRODUCIBLE_TERRAINS } from "../../../constants/mappings";
import {
  ACTION_MENU_SIZE,
  PRODUCE_MENU_SIZE,
  STAGE_BACKGROUND_COLOR,
  TILE_SIZE,
} from "../../../constants/rendering";
import { useWindowSize } from "../../../hooks/useWindowSize";
import { useCameraStore } from "../../../store/cameraStore";
import { isInputLocked, useGameStore } from "../../../store/gameStore";
import { globalToGrid, menuPosition, type Point, type Size } from "../../../utils/camera";
import { listenWheel, MapGestures } from "../../../utils/mapGestures";
import { CursorLayer } from "../CursorLayer";
import { MapLayer } from "../MapLayer";
import { ReachableLayer } from "../ReachableLayer";
import "../pixi";
import { UnitLayer } from "../UnitLayer";
import { gameSurface } from "./index.css";

/**
 * 描画領域の大きさを、表示領域に合わせるコンポーネント
 * Application の width と height は最初の 1 回しか効かないので、変わるたびに伝えます。
 */
const CanvasSize = ({ width, height }: Size) => {
  // 準備ができる前にも描画されることがあり、そのときはまだ renderer がない
  const { app, isInitialised } = useApplication();
  useLayoutEffect(() => {
    if (isInitialised) app.renderer.resize(width, height);
  }, [app, isInitialised, width, height]);
  return null;
};

interface GameCanvasProps {
  /** 窓のうち、盤面に使わない右側と下側の幅 (px) */
  reservedRight: number;
  reservedBottom: number;
  /** 地形の上、部隊の下に重ねるもの。位置は等倍のマップの座標 */
  underUnits?: ReactNode;
  /** 部隊の上に重ねるもの */
  overUnits?: ReactNode;
  /** 部隊の濃さ。省くと、すべてそのまま描く */
  unitAlpha?: (unitId: string) => number;
}

/**
 * ゲームキャンバスコンポーネント
 * PixiJSのApplication上にマップやユニット、カーソル等のゲーム盤面を描画し、
 * ドラッグによる移動、ホイールとピンチによる拡大縮小、クリックによる操作のハンドリングを行います。
 */
export const GameCanvas = (props: GameCanvasProps) => {
  const { reservedRight, reservedBottom, underUnits, overUnits, unitAlpha } = props;
  // Zustand のセレクタを用いて必要な状態のみを個別に購読する (再描画の抑制)
  const mapData = useGameStore((state) => state.mapData);
  const unitData = useGameStore((state) => state.unitData);
  const interactionState = useGameStore((state) => state.interactionState);
  const reachableCells = useGameStore((state) => state.reachableCells);
  const targetableUnits = useGameStore((state) => state.targetableUnits);
  const pendingTargetAction = useGameStore((state) => state.pendingTargetAction);
  const topology = useGameStore((state) => state.topology);
  const setHoveredCell = useGameStore((state) => state.setHoveredCell);
  const selectUnit = useGameStore((state) => state.selectUnit);
  const selectMoveTarget = useGameStore((state) => state.selectMoveTarget);
  const executeAction = useGameStore((state) => state.executeAction);
  const cancelInteraction = useGameStore((state) => state.cancelInteraction);
  const openProduceMenu = useGameStore((state) => state.openProduceMenu);
  const executeDropTarget = useGameStore((state) => state.executeDropTarget);

  const camera = useCameraStore((state) => state.camera);
  const viewport = useCameraStore((state) => state.viewport);
  const setViewport = useCameraStore((state) => state.setViewport);
  const setMap = useCameraStore((state) => state.setMap);
  const panBy = useCameraStore((state) => state.panBy);
  const pinch = useCameraStore((state) => state.pinch);
  const zoomAt = useCameraStore((state) => state.zoomAt);

  const columns = mapData[0]?.length || 0;
  const rows = mapData.length;

  // 窓の大きさと、ほかのパネルが取る場所に、盤面の表示領域を追従させる
  const { width, height } = useWindowSize();
  useEffect(
    () => setViewport({ width: width - reservedRight, height: height - reservedBottom }),
    [width, height, reservedRight, reservedBottom, setViewport],
  );

  useEffect(() => setMap(columns, rows, topology), [columns, rows, topology, setMap]);

  const surfaceRef = useRef<HTMLDivElement>(null);
  const [gestures] = useState(() => new MapGestures());

  useEffect(() => {
    const surface = surfaceRef.current;
    if (!surface) return;
    const stopWheel = listenWheel(surface, zoomAt);
    // ブラウザが指の操作を取り上げたときは、押したままの指として残さない
    const handleCancel = (e: PointerEvent) => gestures.cancel(e.pointerId);
    surface.addEventListener("pointercancel", handleCancel);
    return () => {
      stopWheel();
      surface.removeEventListener("pointercancel", handleCancel);
    };
  }, [zoomAt, gestures]);

  // Pixi の準備は非同期で、終わった直後には準備を始めた時点の古い内容が描かれる。
  // その間に変わった表示領域や盤面が反映されるよう、準備ができたらもう一度描画する
  const [, setPixiReady] = useState(false);

  const [hoverX, setHoverX] = useState(-1);
  const [hoverY, setHoverY] = useState(-1);

  /**
   * 画面上の位置 (px) からグリッド上のセル情報・座標・ユニットを取得する
   * @param point 画面上の位置
   */
  const getCellData = (point: Point) => {
    // Pixi は盤面の外の動きも伝える。隣のパネルの下にあるはずのマスを指したことにしない
    if (point.x < 0 || point.y < 0 || point.x > viewport.width || point.y > viewport.height) {
      return null;
    }
    const { gridX, gridY } = globalToGrid(point, camera, topology);

    // グリッド範囲外チェック
    if (gridY < 0 || gridY >= rows || gridX < 0 || gridX >= columns) {
      return null;
    }

    const cellType = mapData[gridY]?.[gridX] || "unknown";
    const unit = unitData.find((u) => u.x === gridX && u.y === gridY) || null;
    return { gridX, gridY, cellType, unit };
  };

  /** ポインターが押された時のイベントハンドラー */
  const handlePointerDown = (e: FederatedPointerEvent) => {
    gestures.down(e.pointerId, { x: e.global.x, y: e.global.y });
  };

  /** ポインターが動いた時のイベントハンドラー */
  const handlePointerMove = (e: FederatedPointerEvent) => {
    const point = { x: e.global.x, y: e.global.y };
    const effect = gestures.move(e.pointerId, point);
    if (effect.kind === "pan") {
      panBy(effect.dx, effect.dy);
    } else if (effect.kind === "pinch") {
      pinch(effect.before, effect.after);
    }

    const cellData = getCellData(point);
    if (cellData) {
      const { gridX, gridY } = cellData;
      if (gridX !== hoverX || gridY !== hoverY) {
        setHoverX(gridX);
        setHoverY(gridY);
        setHoveredCell(gridX, gridY);
      }
    } else {
      setHoverX(-1);
      setHoverY(-1);
    }
  };

  /** ポインターが離された時のイベントハンドラー。クリックなら、状態に応じた操作をする */
  const handlePointerUp = (e: FederatedPointerEvent) => {
    const effect = gestures.up(e.pointerId, { x: e.global.x, y: e.global.y });
    if (effect.kind !== "tap") return;

    const cellData = getCellData(effect.point);
    if (!cellData) return;
    const { gridX, gridY, unit, cellType } = cellData;
    // メニューは、押したマスの所に、画面からはみ出さないように開く
    const positionOf = (menu: Size) => menuPosition(gridX, gridY, camera, topology, viewport, menu);

    // AI思考中と、参謀が手を実行している間は、一切のプレイヤー入力を無視
    if (isInputLocked(useGameStore.getState())) return;

    // インタラクションの状態マシン
    if (interactionState === "idle") {
      if (unit) {
        // ユニットがタップされたら選択状態に
        const { screenX, screenY } = positionOf(ACTION_MENU_SIZE);
        selectUnit(unit.id, screenX, screenY);
      } else if (PRODUCIBLE_TERRAINS.includes(cellType)) {
        // 生産可能な拠点がタップされたら生産メニューを開く
        const { screenX, screenY } = positionOf(PRODUCE_MENU_SIZE);
        openProduceMenu(gridX, gridY, screenX, screenY);
      } else {
        cancelInteraction();
      }
    } else if (interactionState === "unit_selected") {
      const isReachable = reachableCells.some((c) => c.x === gridX && c.y === gridY);
      if (isReachable) {
        // 移動範囲内であれば目的地を選択
        const { screenX, screenY } = positionOf(ACTION_MENU_SIZE);
        selectMoveTarget(gridX, gridY, screenX, screenY);
      } else {
        cancelInteraction();
      }
    } else if (interactionState === "target_selection") {
      const target = targetableUnits.find(
        (candidate) => candidate.x === gridX && candidate.y === gridY,
      );
      if (target && pendingTargetAction) {
        // engine が返した対象だけに、選択中のアクションを実行する
        executeAction(pendingTargetAction, target.id);
      } else {
        cancelInteraction();
      }
    } else if (interactionState === "drop_target_selection") {
      // 降車可能マスが選択されたら降車処理実行
      const isDroppable = reachableCells.some((c) => c.x === gridX && c.y === gridY);
      if (isDroppable) {
        executeDropTarget(gridX, gridY);
      } else {
        cancelInteraction();
      }
    } else if (
      interactionState === "action_menu" ||
      interactionState === "produce_menu" ||
      interactionState === "drop_unit_selection"
    ) {
      cancelInteraction();
    }
  };

  return (
    <div ref={surfaceRef} className={gameSurface}>
      <Application
        width={viewport.width}
        height={viewport.height}
        backgroundColor={STAGE_BACKGROUND_COLOR}
        autoDensity={true}
        onInit={() => setPixiReady(true)}
      >
        <CanvasSize width={viewport.width} height={viewport.height} />
        <pixiContainer
          eventMode="static"
          onPointerDown={handlePointerDown}
          onPointerMove={handlePointerMove}
          onPointerUp={handlePointerUp}
          onPointerUpOutside={handlePointerUp}
        >
          <pixiSprite
            texture={Texture.WHITE}
            width={viewport.width}
            height={viewport.height}
            alpha={0}
          />
          <pixiContainer x={camera.x} y={camera.y} scale={camera.scale}>
            <MapLayer />
            {underUnits}
            <ReachableLayer tileSize={TILE_SIZE} />
            <UnitLayer alphaOf={unitAlpha} />
            {overUnits}
            {hoverX >= 0 && hoverY >= 0 && (
              <CursorLayer x={hoverX} y={hoverY} tileSize={TILE_SIZE} />
            )}
          </pixiContainer>
        </pixiContainer>
      </Application>
    </div>
  );
};
