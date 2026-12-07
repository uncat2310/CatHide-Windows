import { forwardRef, useImperativeHandle, useRef, type HTMLAttributes } from "react";
import { useGlassSurface } from "../engine/EngineContext";

interface Props extends HTMLAttributes<HTMLDivElement> {
  radius?: number | "capsule";
  frost?: number;
  extraWidth?: () => number;
  shadow?: number;
}

/** A transparent element the WebGL layer draws a liquid-glass panel behind: the editor's bars over the
 *  picture. Every other panel is Acrylic, a plain element with the `acrylic` class (styles.css). */
export const Glass = forwardRef<HTMLDivElement, Props>(function Glass(
  { radius = "capsule", frost = 0.2, extraWidth, shadow, ...rest },
  outer,
) {
  const ref = useRef<HTMLDivElement>(null);
  useImperativeHandle(outer, () => ref.current!);
  useGlassSurface(ref, { radius, frost, extraWidth, shadow });
  return <div ref={ref} {...rest} />;
});

export function Divider() {
  return <span className="divider" aria-hidden="true" />;
}
