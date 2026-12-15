import { RotateCcw, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { comboFromEvent, formatCombo } from "../lib/shortcuts";
import { standaloneKey, useSnipHotkey, type SnipHotkey } from "../lib/snipHotkey";

/**
 * The system-wide screenshot hotkey: click, then press the new combination (Esc cancels). Used in
 * settings and on the welcome page. `children` renders the label beside it.
 */
export function SnipKey({ children, compact, kind = "snip" }: { children?: React.ReactNode; compact?: boolean; kind?: "snip" | "select" }) {
  const snip = useSnipHotkey(kind);
  const [recording, setRecording] = useState(false);
  const [note, setNote] = useState<string | null>(null);
  const snipRef = useRef<SnipHotkey>(snip);
  snipRef.current = snip;
  const record = (on: boolean) => {
    setRecording(on);
    setNote(null);
    if (on) snip.pause();
    else snip.restore();
  };

  useEffect(() => {
    if (!recording) return;
    const key = (e: KeyboardEvent) => {
      if (e.key === "Tab") return record(false);
      e.preventDefault();
      e.stopPropagation();
      if (e.key === "Escape") return record(false);
      const c = comboFromEvent(e);
      if (!c) return;
      if (!c.ctrl && !c.alt && !c.shift && !standaloneKey(e)) {
        setNote("单独的字母或数字键会妨碍打字，请加上 Ctrl、Alt 或 Shift");
        return;
      }
      setRecording(false);
      setNote(null);
      snipRef.current.set(e, formatCombo(c));
    };
    window.addEventListener("keydown", key, true);
    return () => window.removeEventListener("keydown", key, true);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [recording]);
  // Leaving mid-recording puts the saved hotkey back.
  useEffect(() => () => void (recording && snipRef.current.restore()), [recording]);

  if (!snip.available) return null;
  return (
    <div className="switch-row stacked">
      <div className="switch-line">
        <span>{children}</span>
        <span className="snip-key">
          <button className={recording ? "kbd recording" : "kbd"} onBlur={() => { if (recording) record(false); }} onClick={() => record(!recording)} aria-label={`${kind === "snip" ? "截图" : "划词翻译"}快捷键：${snip.enabled ? snip.label : "未设置"}，点击修改`}>
            {recording ? "按下新的快捷键…" : snip.enabled ? snip.label : "未设置"}
          </button>
          {!compact && (
            <>
              <button className="icon-btn" disabled={snip.enabled && snip.label === snip.defaultLabel} onClick={() => (setNote(null), snip.setDefault())} aria-label={`恢复默认的 ${snip.defaultLabel}`} data-tip={`恢复默认 ${snip.defaultLabel}`}>
                <RotateCcw size={13} strokeWidth={2} />
              </button>
              <button className="icon-btn" disabled={!snip.enabled} onClick={() => (setNote(null), snip.disable())} aria-label="不用快捷键" data-tip="不用快捷键">
                <X size={13} strokeWidth={2} />
              </button>
            </>
          )}
        </span>
      </div>
      {note && <small className="warn">{note}</small>}
      {!note && snip.enabled && !snip.ok && <small className="warn">{snip.label} 已被其他程序{kind === "snip" ? "（例如 Snipaste）" : ""}占用，请换一个。</small>}
    </div>
  );
}
