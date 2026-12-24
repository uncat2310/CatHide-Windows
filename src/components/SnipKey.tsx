import { useEffect, useRef, useState } from "react";
import { comboFromEvent, formatCombo } from "../lib/shortcuts";
import { standaloneKey, type SnipHotkey } from "../lib/snipHotkey";

/** Keep Windows from acting on the current hotkey while recording a replacement. */
export function SnipKey({ children, hotkey, label, other }: {
  children: React.ReactNode; hotkey: SnipHotkey; label: string; other?: SnipHotkey;
}) {
  const [recording, setRecording] = useState(false);
  const [note, setNote] = useState<string | null>(null);
  const active = useRef(false);
  const refs = useRef({ hotkey, other });
  refs.current = { hotkey, other };

  const finish = (commit?: (key: SnipHotkey) => void) => {
    if (!active.current) return;
    active.current = false;
    const { hotkey, other } = refs.current;
    if (commit) commit(hotkey);
    else hotkey.restore();
    other?.restore();
    setRecording(false);
    setNote(null);
  };

  useEffect(() => {
    if (!recording) return;
    const key = (e: KeyboardEvent) => {
      if (e.key === "Tab") return finish();
      e.preventDefault();
      e.stopImmediatePropagation();
      if (e.repeat) return;
      if (e.key === "Escape") return finish();
      if (e.key === "Backspace" || e.key === "Delete") return finish(h => h.disable());
      const c = comboFromEvent(e);
      if (!c) return;
      if (e.metaKey || (!c.ctrl && !c.alt && !c.shift && !standaloneKey(e))) {
        setNote("请搭配 Ctrl、Alt 或 Shift");
        return;
      }
      const value = formatCombo(c);
      const { other } = refs.current;
      if (other?.enabled && other.label === value) {
        setNote("已用于另一项快捷键");
        return;
      }
      finish(h => h.set(e, value));
    };
    window.addEventListener("keydown", key, true);
    const cancel = () => finish();
    window.addEventListener("blur", cancel);
    return () => {
      window.removeEventListener("keydown", key, true);
      window.removeEventListener("blur", cancel);
      if (active.current) {
        active.current = false;
        refs.current.hotkey.restore();
        refs.current.other?.restore();
      }
    };
  }, [recording]);

  if (!hotkey.available) return null;
  const value = hotkey.enabled ? hotkey.label : "未设置";
  return (
    <div className="switch-row stacked">
      <div className="switch-line">
        <span>{children}</span>
        <button className={recording ? "kbd recording" : "kbd"} onBlur={() => finish()} onClick={() => {
          if (active.current) return finish();
          active.current = true;
          hotkey.pause();
          other?.pause();
          setRecording(true);
        }} aria-label={`${label}快捷键，${recording ? "等待输入" : value}`} data-tip="按新键替换，Backspace 清空，Esc 取消">
          {recording ? "按下快捷键…" : value}
        </button>
      </div>
      {note && <small className="warn" role="status">{note}</small>}
      {!recording && hotkey.enabled && !hotkey.ok && <small className="warn" role="status">{hotkey.label} 不可用，请换一个快捷键。</small>}
    </div>
  );
}
