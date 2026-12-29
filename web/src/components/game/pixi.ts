/**
 * @file pixi.ts
 * @description 盤面の描画に使う Pixi の部品を @pixi/react に登録し、JSX で使えるようにします。
 * `<pixiContainer>` などを書くファイルは、必ずこのファイルを読み込みます。
 */
import { extend } from "@pixi/react";
import { Container, Graphics, Sprite, Text } from "pixi.js";

extend({ Container, Graphics, Sprite, Text });
