import { useEffect, useRef } from "react";
import { Segmented } from "../controls/segmented";
import { useEngine } from "../engine/EngineContext";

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
}

/** React wrapper around the imperative liquid-glass segmented control. Keep `options` referentially stable. */
export function SegmentedControl<T extends string>({ options, value, onChange, ariaLabel, width, title }: Props<T>) {
  const engine = useEngine();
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
    );
    ctl.current = c;
    return () => c.destroy();
  }, [engine, options]);

  useEffect(() => {
    ctl.current?.setIndex(index);
  }, [index]);

  return <div ref={ref} aria-label={ariaLabel} data-tip={title} style={{ width }} />;
}
