import type { PixiElements } from "@pixi/react";
import "../pixi";
import { useTexture } from "./useTexture";

type ImageSpriteProps = Omit<PixiElements["pixiSprite"], "texture"> & {
  /** 画像の URL */
  image: string;
};

/**
 * 画像スプライトコンポーネント
 * URL で指定した画像を読み込んで表示します。読み込みが終わるまでは何も表示しません。
 */
export const ImageSprite = ({ image, ...props }: ImageSpriteProps) => {
  const texture = useTexture(image);
  return <pixiSprite {...props} texture={texture} />;
};
