import { SegmentedControl as GlassSegments } from "glisse";
import { useEffect, useRef, useState, type PointerEvent as ReactPointer, type ReactNode } from "react";
import { draggedIndex } from "../lib/segmentDrag";

export interface SegmentOption<T extends string> {
  value: T;
  label: ReactNode;
}

interface Props<T extends string> {
  options: readonly SegmentOption<T>[];
  value: T;
  onChange: (v: T) => void;
  /** Live presentation only. Expensive actions such as translation run on commit. */
  onPreview?: (v: T | null) => void;
  ariaLabel: string;
  title?: string;
  /** Each segment's width (glisse's are 84px, an iOS control's; the editor's bars are denser). */
  segment: number;
}

/** glisse's segmented control (its thumb lifts into a lens while held), typed to our values. */
export function SegmentedControl<T extends string>({ options, value, onChange, onPreview, ariaLabel, title, segment }: Props<T>) {
  const drag = useRef<AbortController | null>(null);
  const outside = useRef(false);
  const [generation, setGeneration] = useState(0);
  useEffect(() => () => drag.current?.abort(), []);

  const begin = (e: ReactPointer<HTMLDivElement>) => {
    if (!onPreview || drag.current || !e.isPrimary || e.button || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
    const bar = e.currentTarget;
    const tabs = Array.from(bar.querySelectorAll<HTMLElement>('[role="radio"]'));
    const first = tabs.findIndex(t => t.contains(e.target as Node));
    if (first < 0 || tabs.length < 2) return;
    const bounds = bar.getBoundingClientRect();
    const pitch = tabs[1].getBoundingClientRect().left - tabs[0].getBoundingClientRect().left;
    const { pointerId, clientX } = e;
    const controller = new AbortController();
    const { signal } = controller;
    drag.current = controller;
    outside.current = false;
    let current = first;
    onPreview(options[first].value);
    const move = (event: PointerEvent) => {
      if (event.pointerId !== pointerId) return;
      outside.current = event.clientY < bounds.top - 24 || event.clientY > bounds.bottom + 24 ||
        event.clientX < bounds.left - 24 || event.clientX > bounds.right + 24;
      const next = outside.current ? -1 : draggedIndex(first, event.clientX - clientX, pitch, tabs.length);
      if (current === next) return;
      current = next;
      onPreview(options[next]?.value ?? null);
    };
    const end = (event?: PointerEvent) => {
      if (event && event.pointerId !== pointerId) return;
      controller.abort();
      drag.current = null;
      onPreview(null);
      outside.current = false;
    };
    window.addEventListener("pointermove", move, { signal, capture: true });
    window.addEventListener("pointerup", move, { signal, capture: true });
    // glisse commits on window.pointerup before this bubble listener runs.
    window.addEventListener("pointerup", end, { signal });
    window.addEventListener("pointercancel", end, { signal });
    bar.addEventListener("lostpointercapture", ev => { if (ev.target === bar && ev instanceof PointerEvent) end(ev); }, { signal });
    window.addEventListener("blur", () => end(), { signal });
    window.addEventListener("keydown", event => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      event.stopImmediatePropagation();
      end();
      // Cancel the library's pending tap as well as a captured drag.
      setGeneration(n => n + 1);
    }, { signal, capture: true });
  };
  return (
    <GlassSegments
      key={generation}
      size="sm"
      onPointerDownCapture={onPreview ? begin : undefined}
      items={options as SegmentOption<T>[]}
      value={value}
      onValueChange={(v) => { if (!outside.current) onChange(v as T); }}
      aria-label={ariaLabel}
      data-tip={title}
      style={{ flex: "none", ["--lg-tab-width" as string]: `${segment}px` }}
    />
  );
}
