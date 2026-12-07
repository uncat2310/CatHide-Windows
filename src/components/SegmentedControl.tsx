import { SegmentedControl as GlassSegments } from "glisse";
import type { ReactNode } from "react";

export interface SegmentOption<T extends string> {
  value: T;
  label: ReactNode;
}

interface Props<T extends string> {
  options: readonly SegmentOption<T>[];
  value: T;
  onChange: (v: T) => void;
  ariaLabel: string;
  title?: string;
  /** Each segment's width (glisse's are 84px, an iOS control's; the editor's bars are denser). */
  segment: number;
}

/**
 * glisse's segmented control (its thumb lifts into a lens while held), typed to our values.
 * It keeps bending although the page turns refraction off: a small control costs little.
 */
export function SegmentedControl<T extends string>({ options, value, onChange, ariaLabel, title, segment }: Props<T>) {
  return (
    <GlassSegments
      size="sm"
      items={options as SegmentOption<T>[]}
      value={value}
      onValueChange={(v) => onChange(v as T)}
      aria-label={ariaLabel}
      data-tip={title}
      data-glisse-refraction="on"
      style={{ flex: "none", ["--lg-tab-width" as string]: `${segment}px` }}
    />
  );
}
