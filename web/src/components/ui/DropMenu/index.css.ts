import { style } from "@vanilla-extract/css";
import { DROP_MENU_MIN_WIDTH, DROP_MENU_Z_INDEX } from "../../../constants/rendering";

/** 降車ユニット選択メニューのポップアップコンテナスタイル */
export const dropMenuContainer = style({
  position: "absolute",
  // 助言のサイドバーが取る場所を除いた、盤面の中央
  top: "calc((100% - var(--reserved-bottom, 0px)) / 2)",
  left: "calc((100% - var(--reserved-right, 0px)) / 2)",
  transform: "translate(-50%, -50%)",
  zIndex: DROP_MENU_Z_INDEX,
  minWidth: `${DROP_MENU_MIN_WIDTH}px`,
});
