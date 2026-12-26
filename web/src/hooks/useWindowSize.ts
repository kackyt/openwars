import { useEffect, useState } from "react";
import type { Size } from "../utils/camera";

const current = (): Size => ({ width: window.innerWidth, height: window.innerHeight });

/** 窓の大きさ (px)。変わると再描画します。 */
export const useWindowSize = (): Size => {
  const [size, setSize] = useState(current);
  useEffect(() => {
    const handleResize = () => setSize(current());
    window.addEventListener("resize", handleResize);
    return () => window.removeEventListener("resize", handleResize);
  }, []);
  return size;
};
