import { RotateCcw, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { formatMB, type EnhancedOcr } from "../lib/enhanced";
import { ACTIONS, actionTitle, comboFromEvent, formatCombo, GROUPS, type Action, type ShortcutStore } from "../lib/shortcuts";
import { useAppPrefs } from "../lib/appPrefs";
import { TranslateSettings } from "./TranslateSettings";
import { openPage, sizeMB, useUpdate } from "../lib/update";
import { standaloneKey, useSnipHotkey } from "../lib/snipHotkey";
import { Glass } from "./Glass";

interface Props {
  shortcuts: ShortcutStore;
  stripExif: boolean;
  onStripExif: (v: boolean) => void;
  enhanced: EnhancedOcr;
  /** 退出猫猫藏藏 (asks first when edits are unexported). */
  onQuit: () => void;
  /** Images with edits that were never exported (updating restarts the app). */
  unsaved: number;
  /** Opened from the "new version" banner: scroll to 更新. */
  focusUpdate?: boolean;
  onClose: () => void;
}

/** Settings (Ctrl+,): export metadata option and in-app shortcut customisation (ShortcutSettingsView). */
export function SettingsDialog({ shortcuts, stripExif, onStripExif, enhanced, onQuit, unsaved, focusUpdate, onClose }: Props) {
  const prefs = useAppPrefs();
  const upd = useUpdate();
  const [confirmUpdate, setConfirmUpdate] = useState(false);
  const updateSec = useRef<HTMLElement>(null);
  useEffect(() => {
    if (focusUpdate && prefs.available) updateSec.current?.scrollIntoView({ block: "center" });
  }, [focusUpdate, prefs.available]);
  const us = upd.state;
  const release = us.kind === "available" || us.kind === "downloading" ? us.release : us.kind === "error" ? us.release : undefined;
  const updateNote =
    us.kind === "checking"
      ? "正在向 GitHub 查询最新版本…"
      : us.kind === "latest"
        ? "已是最新版本。"
        : us.kind === "available"
          ? `发现新版本 ${us.release.version}（约 ${sizeMB(us.release.exe_size)}）。更新会下载并校验新版本，替换当前的 exe 后自动重启。`
          : us.kind === "downloading"
            ? `正在下载 ${us.release.version}：${sizeMB(us.done)} / ${sizeMB(us.total)}`
            : us.kind === "error"
              ? null
              : "点「检查更新」看看有没有新版本。";
  const [recording, setRecording] = useState<Action | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const snip = useSnipHotkey();
  const [recordingSnip, setRecordingSnip] = useState(false);
  const [snipNote, setSnipNote] = useState<string | null>(null);
  const recordingSnipRef = useRef(false);
  recordingSnipRef.current = recordingSnip;
  const recordSnip = (on: boolean) => {
    setRecordingSnip(on);
    setSnipNote(null);
    if (on) snip.pause();
    else snip.restore();
  };

  // While recording, the next key press becomes the shortcut (Esc cancels).
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (recordingSnip) {
        e.preventDefault();
        e.stopPropagation();
        if (e.key === "Escape") return recordSnip(false);
        const c = comboFromEvent(e);
        if (!c) return;
        if (!c.ctrl && !c.alt && !c.shift && !standaloneKey(e)) {
          setSnipNote("单独的字母或数字键会妨碍打字，请加上 Ctrl、Alt 或 Shift");
          return;
        }
        setRecordingSnip(false);
        setSnipNote(null);
        snip.set(e, formatCombo(c));
        return;
      }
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
  }, [recording, recordingSnip, shortcuts, onClose, snip]);

  // Leaving the dialog mid-recording puts the saved hotkey back.
  useEffect(() => () => void (recordingSnipRef.current && snip.restore()), []);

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

        {snip.available && (
          <section className="settings-sec">
            <h3>截图</h3>
            <div className="switch-row stacked">
              <div className="switch-line">
                <span>
                  截图快捷键
                  <small>在任何地方按下即可框选截图，可直接标注、复制或保存，按 E 送进这里精修。</small>
                </span>
                <span className="snip-key">
                  <button className={recordingSnip ? "kbd recording" : "kbd"} onClick={() => recordSnip(!recordingSnip)} aria-label={`截图快捷键：${snip.enabled ? snip.label : "未设置"}，点击修改`}>
                    {recordingSnip ? "按下新的快捷键…" : snip.enabled ? snip.label : "未设置"}
                  </button>
                  <button className="icon-btn" disabled={snip.enabled && snip.label === "F1"} onClick={() => (setSnipNote(null), snip.setDefault())} aria-label="恢复默认的 F1" data-tip="恢复默认 F1">
                    <RotateCcw size={13} strokeWidth={2} />
                  </button>
                  <button className="icon-btn" disabled={!snip.enabled} onClick={() => (setSnipNote(null), snip.disable())} aria-label="不用快捷键" data-tip="不用快捷键">
                    <X size={13} strokeWidth={2} />
                  </button>
                </span>
              </div>
              {snipNote && <small className="warn">{snipNote}</small>}
              {!snipNote && snip.enabled && !snip.ok && <small className="warn">{snip.label} 已被其他程序（例如 Snipaste）占用，请换一个组合键。也可以在任务栏右下角的猫猫藏藏图标上右键选「截图」。</small>}
            </div>
            {prefs.available && (
              <label className="switch-row">
                <span>
                  截图带圆角
                  <small>复制、保存和送进这里精修的截图四角变圆（圆角外透明），像 macOS 的窗口截图。导出为 JPEG 时圆角外是白色。</small>
                </span>
                <input type="checkbox" role="switch" checked={prefs.rounded} onChange={(e) => prefs.set("rounded", e.target.checked)} />
              </label>
            )}
            {prefs.available && prefs.rounded && (
              <label className="switch-row">
                <span>
                  圆角外填充背景色
                  <small>Telegram、微信等聊天软件发图时会把透明部分变成白色。打开后圆角外改用截图边缘的颜色填充，发过去不会有白边（这些软件本身会给图片加圆角）。</small>
                </span>
                <input type="checkbox" role="switch" checked={prefs.cornerFill} onChange={(e) => prefs.set("cornerFill", e.target.checked)} />
              </label>
            )}
          </section>
        )}

        {prefs.available && <TranslateSettings />}

        {prefs.available && (
          <section className="settings-sec">
            <h3>启动与常驻</h3>
            <label className="switch-row">
              <span>
                开机时自动启动
                <small>登录 Windows 后在后台启动，不弹出窗口，随时可以按快捷键截图。</small>
              </span>
              <input type="checkbox" role="switch" checked={prefs.autostart} onChange={(e) => prefs.set("autostart", e.target.checked)} />
            </label>
            <div className="switch-row stacked">
              <label className="switch-line">
                <span>
                  在任务栏右下角显示图标
                  <small>
                    {prefs.tray
                      ? "关掉窗口后猫猫藏藏留在这里，几乎不占内存；右键图标可以截图或退出。"
                      : "图标已隐藏：关掉窗口后猫猫藏藏仍在后台，快捷键照常可用。再次打开猫猫藏藏就能回到窗口，要完全退出请点右边的按钮。"}
                  </small>
                </span>
                <input type="checkbox" role="switch" checked={prefs.tray} onChange={(e) => prefs.set("tray", e.target.checked)} />
              </label>
              {!prefs.tray && (
                <div className="addon">
                  <small>后台运行中</small>
                  <button className="btn small" onClick={onQuit}>
                    退出猫猫藏藏
                  </button>
                </div>
              )}
            </div>
            {prefs.message && <small className="warn">{prefs.message}</small>}
          </section>
        )}

        {prefs.available && (
          <section className="settings-sec" ref={updateSec}>
            <h3>更新</h3>
            <div className="switch-row stacked">
              <div className="switch-line">
                <span>
                  当前版本 {prefs.version}
                  {updateNote && <small>{updateNote}</small>}
                </span>
                <span className="snip-key">
                  {release && us.kind !== "downloading" && (
                    <button className="btn small" onClick={() => void openPage(release.page)}>
                      {us.kind === "error" ? "下载页面" : "更新说明"}
                    </button>
                  )}
                  {release && us.kind !== "downloading" ? (
                    <button
                      className="btn small primary"
                      onClick={() => {
                        if (unsaved > 0 && !confirmUpdate) setConfirmUpdate(true);
                        else void upd.install(release);
                      }}
                    >
                      {confirmUpdate ? "仍然更新" : us.kind === "error" ? "重试" : "立即更新"}
                    </button>
                  ) : (
                    us.kind !== "downloading" && (
                      <button className="btn small" disabled={us.kind === "checking"} onClick={() => void upd.check()}>
                        检查更新
                      </button>
                    )
                  )}
                </span>
              </div>
              {us.kind === "downloading" && (
                <div className="dl" role="progressbar" aria-valuemin={0} aria-valuemax={us.total} aria-valuenow={us.done}>
                  <i style={{ width: `${(100 * us.done) / Math.max(1, us.total)}%` }} />
                  <small>
                    {sizeMB(us.done)} / {sizeMB(us.total)}
                  </small>
                </div>
              )}
              {confirmUpdate && us.kind === "available" && <small className="warn">更新会重启猫猫藏藏，{unsaved} 个文件里还没导出的修改会丢失。再点一次「仍然更新」继续。</small>}
              {us.kind === "error" && <small className="warn">{us.message}</small>}
            </div>
            <label className="switch-row">
              <span>
                自动检查更新
                <small>每天最多一次，启动后在后台向 GitHub 查询最新版本，有新版本时提醒你；只读取公开的版本信息，不发送任何个人信息。</small>
              </span>
              <input type="checkbox" role="switch" checked={prefs.autoUpdate} onChange={(e) => prefs.set("autoUpdate", e.target.checked)} />
            </label>
          </section>
        )}

        {enhanced.available && (
          <section className="settings-sec">
            <h3>自动识别</h3>
            <div className="switch-row stacked">
              <label className="switch-line">
                <span>
                  增强识别（支持手写）
                  <small>
                    用 PaddleOCR 模型在本机再读一遍，能认出手写字和较难辨认的文字，图片不会上传。首次开启需下载约 {formatMB(enhanced.size)} 组件，每张图的识别会多花 2 秒左右。
                  </small>
                </span>
                <input
                  type="checkbox"
                  role="switch"
                  checked={enhanced.enabled || !!enhanced.progress}
                  disabled={!!enhanced.progress}
                  onChange={(e) => enhanced.setEnabled(e.target.checked)}
                />
              </label>
              {enhanced.progress && (
                <div className="dl" role="progressbar" aria-valuemin={0} aria-valuemax={enhanced.progress[1]} aria-valuenow={enhanced.progress[0]}>
                  <i style={{ width: `${(100 * enhanced.progress[0]) / Math.max(1, enhanced.progress[1])}%` }} />
                  <small>
                    正在下载 {formatMB(enhanced.progress[0])} / {formatMB(enhanced.progress[1])}
                  </small>
                </div>
              )}
              {enhanced.installed && !enhanced.progress && (
                <div className="addon">
                  <small>组件已安装（{formatMB(enhanced.size)}）</small>
                  <button className="btn small" onClick={enhanced.remove}>
                    删除组件
                  </button>
                </div>
              )}
              {enhanced.message && <small className="warn">{enhanced.message}</small>}
            </div>
          </section>
        )}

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
