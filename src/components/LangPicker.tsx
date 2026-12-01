import { TARGET_CHIPS, type TargetLang } from "../lib/translate";
import { SegmentedControl } from "./SegmentedControl";

const OPTIONS = TARGET_CHIPS.map((c) => ({ value: c.id, html: c.label }));

/**
 * 中 英 日 韩 on a translation: the same liquid-glass segmented control as the main window's
 * tools — tap one, or press and drag the thumb (it becomes a magnifying glass lens) and let go
 * on the language. The translation starts on release, not while passing over the others.
 */
export function LangPicker({ value, onPick }: { value: TargetLang; onPick: (t: TargetLang) => void }) {
  return (
    <div className="lang-picker">
      <SegmentedControl options={OPTIONS} value={value} onChange={onPick} ariaLabel="译成" title="点选或按住拖动，换一种语言重新翻译" width={132} live={false} />
    </div>
  );
}
