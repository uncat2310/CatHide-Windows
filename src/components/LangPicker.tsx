import { TARGET_CHIPS, type TargetLang } from "../lib/translate";
import { SegmentedControl } from "./SegmentedControl";

const OPTIONS = TARGET_CHIPS.map((c) => ({ value: c.id, label: c.label }));

/**
 * 中 英 日 韩 on a translation: the same glisse segmented control as the main window's tools —
 * tap one, or press and drag the thumb (it lifts into a lens) and let go on the language.
 */
export function LangPicker({ value, onPick }: { value: TargetLang; onPick: (t: TargetLang) => void }) {
  return (
    <div className="lang-picker">
      <SegmentedControl options={OPTIONS} value={value} onChange={onPick} ariaLabel="译成" title="点选或按住拖动，换一种语言重新翻译" segment={40} />
    </div>
  );
}
