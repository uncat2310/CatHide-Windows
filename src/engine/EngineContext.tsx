import { createContext, useContext } from "react";
import type { GlassEngine } from "./engine";

export const EngineContext = createContext<GlassEngine | null>(null);

export function useEngine(): GlassEngine {
  const e = useContext(EngineContext);
  if (!e) throw new Error("useEngine must be used inside <EngineContext.Provider>");
  return e;
}
