import { RotateCcw, X } from "lucide-react";
import { useEffect, useState } from "react";
import { ACTIONS, actionTitle, comboFromEvent, formatCombo, GROUPS, type Action, type ShortcutStore } from "../lib/shortcuts";
import { Glass } from "./Glass";

interface Props {
  shortcuts: ShortcutStore;
  stripExif: boolean;
  onStripExif: (v: boolean) => void;
  onClose: () => void;
}

/** Settings (Ctrl+,): export metadata option and in-app shortcut customisation (ShortcutSettingsView). */
export function SettingsDialog({ shortcuts, stripExif, onStripExif, onClose }: Props) {
  const [recording, setRecording] = useState<Action | null>(null);
  const [note, setNote] = useState<string | null>(null);

  // While recording, the next key press becomes the shortcut (Esc cancels).
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (!recording) {
        if (e.key === "Escape") onClose();
        return;
      }
      e.preventDefault();
      e.stopPropagation();
      if (e.key === "Escape") {
        setRecording(null);
        return;
      }
      const c = comboFromEvent(e);
      if (!c) return; // wait for a real key after the modifiers
      const moved = shortcuts.set(recording, c);
      setNote(
        !moved
          ? null
          : moved.cleared
            ? `${formatCombo(c)} 原来属于「${actionTitle(moved.action)}」，它现在没有快捷键了`
            : `${formatCombo(c)} 原来属于「${actionTitle(moved.action)}」，它已改回默认的 ${shortcuts.label(moved.action)}`,
      );
      setRecording(null);
    };
    window.addEventListener("keydown", key, true);
    return () => window.removeEventListener("keydown", key, true);
  }, [recording, shortcuts, onClose]);

  return (
    <div className="scrim" onPointerDown={(e) => e.target === e.currentTarget && onClose()}>
      <Glass className="dialog settings" radius={20} frost={0.55} role="dialog" aria-labelledby="settings-title">
        <header className="settings-head">
          <h2 id="settings-title">设置</h2>
          <button className="icon-btn" onClick={onClose} aria-label="关闭设置" data-tip="关闭 (Esc)">
            <X size={16} strokeWidth={2} />
          </button>
        </header>

        <section className="settings-sec">
          <h3>导出</h3>
          <label className="switch-row">
            <span>
              导出时清除 EXIF / GPS 等元数据
              <small>关闭后，JPEG 和 PNG 会保留原图的相机、拍摄时间和 GPS 位置（方向已自动校正）。只对从文件打开的图片有效。</small>
            </span>
            <input type="checkbox" role="switch" checked={stripExif} onChange={(e) => onStripExif(e.target.checked)} />
          </label>
        </section>

        <section className="settings-sec">
          <div className="sec-head">
            <h3>快捷键</h3>
            <button className="btn small" onClick={() => (shortcuts.resetAll(), setNote("已恢复全部默认快捷键"))}>
              全部恢复默认
            </button>
          </div>
          <p className="hint">点击右侧按键后按下新的组合键，Esc 取消。只在本应用内生效，不会占用系统快捷键。</p>
          {note && <p className="note">{note}</p>}
          <div className="sc-list">
            {GROUPS.map((g) => (
              <div key={g.id} className="sc-group">
                <h4>{g.title}</h4>
                {ACTIONS.filter((a) => a.group === g.id).map((a) => (
                  <div key={a.id} className="sc-row">
                    <span>{a.title}</span>
                    <button
                      className={recording === a.id ? "kbd recording" : "kbd"}
                      onClick={() => setRecording(recording === a.id ? null : a.id)}
                      aria-label={`${a.title}：${shortcuts.label(a.id)}，点击修改`}
                    >
                      {recording === a.id ? "按下新的快捷键…" : shortcuts.label(a.id)}
                    </button>
                    <button
                      className="icon-btn"
                      disabled={!shortcuts.isCustom(a.id)}
                      onClick={() => shortcuts.reset(a.id)}
                      aria-label={`恢复「${a.title}」的默认快捷键`}
                      data-tip="恢复默认"
                    >
                      <RotateCcw size={13} strokeWidth={2} />
                    </button>
                  </div>
                ))}
              </div>
            ))}
          </div>
        </section>
      </Glass>
    </div>
  );
}
