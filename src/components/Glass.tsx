import { forwardRef, useImperativeHandle, useRef, type HTMLAttributes } from "react";
import { useGlassSurface } from "../engine/EngineContext";

interface Props extends HTMLAttributes<HTMLDivElement> {
  radius?: number | "capsule";
  frost?: number;
  extraWidth?: () => number;
  shadow?: number;
  /** A plain card instead of glass (nothing behind it to refract, e.g. on the home screen). */
  plain?: boolean;
}

/** A transparent element the WebGL layer draws a liquid-glass panel behind. */
export const Glass = forwardRef<HTMLDivElement, Props>(function Glass(
  { radius = "capsule", frost = 0.2, extraWidth, shadow, plain, className, ...rest },
  outer,
) {
  const ref = useRef<HTMLDivElement>(null);
  const none = useRef<HTMLDivElement>(null);
  useImperativeHandle(outer, () => ref.current!);
  useGlassSurface(plain ? none : ref, { radius, frost, extraWidth, shadow });
  return <div ref={ref} className={plain ? `${className ?? ""} plain` : className} {...rest} />;
});

export function Divider() {
  return <span className="divider" aria-hidden="true" />;
}
