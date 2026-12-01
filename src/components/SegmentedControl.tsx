import { useContext, useEffect, useRef } from "react";
import { liquidHost } from "../controls/liquidHost";
import { Segmented } from "../controls/segmented";
import { EngineContext } from "../engine/EngineContext";

export interface SegmentOption<T extends string> {
  value: T;
  /** Label markup (may include an inline SVG icon). */
  html: string;
}

interface Props<T extends string> {
  options: readonly SegmentOption<T>[];
  value: T;
  onChange: (v: T) => void;
  ariaLabel: string;
  width: number;
  title?: string;
  /** The value follows the lens while dragging (default), or changes on release. */
  live?: boolean;
}

/** React wrapper around the imperative liquid-glass segmented control. Keep `options` referentially stable. */
export function SegmentedControl<T extends string>({ options, value, onChange, ariaLabel, width, title, live = true }: Props<T>) {
  // The main window's WebGL glass, or (the 划词 popup) the CSS lens host.
  const engine = useContext(EngineContext) ?? liquidHost();
  const ref = useRef<HTMLDivElement>(null);
  const ctl = useRef<Segmented | null>(null);
  const latest = useRef({ options, onChange });
  latest.current = { options, onChange };
  const index = Math.max(0, options.findIndex((o) => o.value === value));
  const indexRef = useRef(index);
  indexRef.current = index;

  useEffect(() => {
    const c = new Segmented(
      engine,
      ref.current!,
      options.map((o) => o.html),
      indexRef.current,
      (i) => latest.current.onChange(latest.current.options[i].value),
      live,
    );
    ctl.current = c;
    return () => c.destroy();
  }, [engine, options, live]);

  useEffect(() => {
    ctl.current?.setIndex(index);
  }, [index]);

  return <div ref={ref} aria-label={ariaLabel} data-tip={title} style={{ width }} />;
}
