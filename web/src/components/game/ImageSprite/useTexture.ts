/**
 * @file useTexture.ts
 * @description 画像の URL から Pixi のテクスチャを読み込むフック。
 */
import { Assets, Texture } from "pixi.js";
import { useEffect, useState } from "react";

/**
 * 画像を読み込み、終わるまでは空のテクスチャを返します。
 * 読み込み済みの画像は、最初の描画からそのまま使います。
 * @param url 画像の URL
 */
export const useTexture = (url: string): Texture => {
  // 別の URL の画像が遅れて届いても表示しないように、どの URL の画像かも覚えておく
  const [loaded, setLoaded] = useState<{ url: string; texture: Texture }>();

  useEffect(() => {
    if (Assets.cache.has(url)) return;
    let active = true;
    Assets.load<Texture>(url)
      .then((texture) => {
        if (active) setLoaded({ url, texture });
      })
      .catch((error: unknown) => console.error(`画像を読み込めません: ${url}`, error));
    return () => {
      active = false;
    };
  }, [url]);

  if (Assets.cache.has(url)) return Assets.cache.get<Texture>(url) ?? Texture.EMPTY;
  return loaded?.url === url ? loaded.texture : Texture.EMPTY;
};
