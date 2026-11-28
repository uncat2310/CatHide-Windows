import { createContext, useContext, useEffect, type RefObject } from "react";
import type { GlassEngine, SurfaceOptions } from "./engine";

export const EngineContext = createContext<GlassEngine | null>(null);

export function useEngine(): GlassEngine {
  const e = useContext(EngineContext);
  if (!e) throw new Error("useEngine must be used inside <EngineContext.Provider>");
  return e;
}

/** Registers the element as a glass panel drawn by the WebGL layer behind it. */
export function useGlassSurface(ref: RefObject<HTMLElement | null>, opts: SurfaceOptions) {
  const engine = useEngine();
  const { radius, frost, extraWidth, shadow } = opts;
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    return engine.addSurface(el, { radius, frost, extraWidth, shadow });
  }, [engine, ref, radius, frost, extraWidth, shadow]);
}
