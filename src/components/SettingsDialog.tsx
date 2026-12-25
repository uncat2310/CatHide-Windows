import { ArrowDownUp, CircleDot, Keyboard, Languages, Pin, Pipette, ScanText, Settings2, Shield, SlidersHorizontal, Video, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { assignSnipKey, SNIP_KEY_DEFAULTS, SNIP_KEY_TITLES } from "../lib/shortcuts";
import type { AppPrefs } from "../lib/appPrefs";
import { TranslateSettings } from "./TranslateSettings";
import { Help } from "./Help";
import { SnipKey } from "./SnipKey";
import { openPage, sizeMB, useUpdate } from "../lib/update";
import { useSnipHotkey } from "../lib/snipHotkey";
import { useDialogFocus } from "../lib/useDialogFocus";
import { Combo } from "./Combo";

function profileLabel(value: string) {
  return <span className="rec-profile">{value.split(" · ").map(text => <span key={text}>{text}</span>)}</span>;
}
/** Index: 1 = system sound, 2 = microphone. */
const REC_SOUND = ["静音", "系统声音", "麦克风", "系统声音与麦克风"];
const REC_COUNTDOWN: [number, string][] = [[0, "关闭"], [3, "3 秒"], [5, "5 秒"], [10, "10 秒"]];
const REC_CURSOR = ["显示", "显示指针与点击效果", "隐藏"];
/** A long folder path as its drive and last two folders ("C:\…\Videos\猫猫藏藏"): the end is what tells folders apart. */
/** What the 保存位置 drop-down offers (it shows the folder itself). */
const REC_DIR_OPEN = "在资源管理器里打开";
const REC_DIR_CHANGE = "更改位置…";
const REC_DIR_RESET = "恢复默认（视频\\猫猫藏藏）";
function shortPath(p: string) {
  const parts = p.split("\\").filter(Boolean);
  return p.length <= 26 || parts.length <= 3 ? p : `${parts[0]}\\…\\${parts.slice(-2).join("\\")}`;
}

interface Props {
  prefs: AppPrefs;
  stripExif: boolean;
  onStripExif: (v: boolean) => void;
  /** 退出猫猫藏藏 (asks first when edits are unexported). */
  onQuit: () => void;
  /** Shows the welcome page again. */
  onWelcome?: () => void;
  /** Images with edits that were never exported (updating restarts the app). */
  unsaved: number;
  /** Opened from the "new version" banner: scroll to 更新. */
  focusUpdate?: boolean;
  newVersion: string | null;
  onUpdateStarted: () => void;
  onClose: () => void;
}

const pages = [
  { id: "general", label: "常规", icon: Settings2 },
  { id: "keys", label: "快捷键", icon: Keyboard },
  { id: "record", label: "录屏", icon: Video },
  { id: "translate", label: "翻译", icon: Languages },
] as const;
type Page = typeof pages[number]["id"];

// Display order follows the paired screenshot tools on both desktops.
// Keep the native command indices stable for existing shortcuts.
const toolKeys = [
  [0, "识别文字", ScanText], [1, "翻译", Languages],
  [6, "自动打码", Shield], [7, "取色", Pipette],
  [2, "贴图", Pin], [3, "长截图", ArrowDownUp],
  [4, "录屏", CircleDot], [5, "精修", SlidersHorizontal],
] as const;

export function SettingsDialog({ prefs, stripExif, onStripExif, onQuit, unsaved, focusUpdate, newVersion, onUpdateStarted, onWelcome, onClose }: Props) {
  const profiles = prefs.recProfiles.map(([height, fps, mb]) =>
    `${height === 1440 ? "2K" : height + "p"} · ${fps} fps · 约 ${mb} MB/分钟`);
  const [page, setPage] = useState<Page>("general");
  const [translationOpened, setTranslationOpened] = useState(false);
  const dialog = useDialogFocus<HTMLDivElement>('[aria-selected="true"]');
  const upd = useUpdate(focusUpdate, newVersion);
  const [confirmUpdate, setConfirmUpdate] = useState(false);
  const updateSec = useRef<HTMLElement>(null);
  useEffect(() => {
    if (focusUpdate && prefs.available) updateSec.current?.scrollIntoView({ block: "center" });
  }, [focusUpdate, prefs.available]);
  const us = upd.state;
  const release = us.kind === "available" || us.kind === "downloading" ? us.release : us.kind === "error" ? us.release : undefined;
  const started = useRef(false);
  useEffect(() => {
    if (!focusUpdate) { started.current = false; return; }
    if (started.current || us.kind !== "available" || us.release.stage.kind === "fetching") return;
    started.current = true;
    setPage("general");
    onUpdateStarted();
    if (unsaved) setConfirmUpdate(true);
    else void upd.install(us.release, 0);
  }, [focusUpdate, us, unsaved, upd.install, onUpdateStarted]);

  const background = us.kind === "available" && prefs.backgroundInstall ? us.release.stage : undefined;
  const updateNote =
    us.kind === "checking"
      ? "正在检查…"
      : us.kind === "latest"
        ? "已是最新版本。"
        : us.kind === "available"
          ? background?.kind === "fetching"
            ? `后台下载 ${us.release.version} · ${Math.floor(100 * background.done / Math.max(1, us.release.exe_size))}%`
            : background?.kind === "ready"
              ? `${us.release.version} 已就绪，托盘空闲后安装`
              : background?.kind === "retry"
                ? "更新暂未完成，将自动重试"
                : `新版 ${us.release.version} · ${sizeMB(us.release.exe_size)}`
          : us.kind === "downloading"
            ? `正在下载 ${us.release.version}`
            : null;

  // The screenshot overlay's keys: which one is waiting for a key, and what happened.
  const [snipRec, setSnipRec] = useState<number | null>(null);
  const [snipNote, setSnipNote] = useState<string | null>(null);
  const keyName = (code: number) => code ? String.fromCharCode(code) : "—";
  const cancelKey = () => {
    setSnipRec(null);
    setSnipNote(null);
  };
  const assign = (index: number, code: number) => {
    const { keys, note } = assignSnipKey(prefs.snipKeys, index, code);
    if (keys) prefs.setSnipKeys(keys);
    setSnipNote(note);
    setSnipRec(null);
  };
  useEffect(() => {
    if (snipRec === null) return;
    const key = (e: KeyboardEvent) => {
      if (e.key === "Tab") return cancelKey();
      e.preventDefault();
      e.stopImmediatePropagation();
      if (e.repeat) return;
      if (e.key === "Escape") return cancelKey();
      if (e.key === "Backspace" || e.key === "Delete") return assign(snipRec, 0);
      if (["Control", "Shift", "Alt", "Meta"].includes(e.key)) return;
      const m = /^(?:Key([A-Z])|Digit([0-9]))$/.exec(e.code);
      if (!m || e.ctrlKey || e.altKey || e.metaKey || e.shiftKey) {
        setSnipNote("仅支持单个字母或数字。");
        return;
      }
      assign(snipRec, (m[1] ?? m[2]).charCodeAt(0));
    };
    window.addEventListener("keydown", key, true);
    return () => window.removeEventListener("keydown", key, true);
  }, [snipRec, prefs]);
  const snipKey = (i: number) => keyName(prefs.snipKeys[i] ?? SNIP_KEY_DEFAULTS[i]);
  const snip = useSnipHotkey();
  const selection = useSnipHotkey("select");
  const globals = [snip, selection];
  const defaultTools = prefs.snipKeys.every((key, i) => key === SNIP_KEY_DEFAULTS[i]);
  const defaultGlobals = globals.every(h => h.enabled && h.label === h.defaultLabel);
  const resetKeys = () => {
    cancelKey();
    if (!defaultGlobals) {
      // Release both before assigning defaults, even when the two keys were swapped.
      globals.forEach(h => h.pause());
      globals.forEach(h => h.setDefault());
    }
    if (!defaultTools) prefs.setSnipKeys(SNIP_KEY_DEFAULTS);
  };
  const tabs = pages.filter(({ id }) => id === "general" || (prefs.available && (id === "translate" || snip.available)));
  const switchPage = (next: Page) => {
    setPage(next);
    if (next === "translate") setTranslationOpened(true);
    cancelKey();
  };
  const panel = (id: Page) => ({
    className: "settings-panel soft-scroll", id: `panel-${id}`, role: "tabpanel", "aria-labelledby": `tab-${id}`, hidden: page !== id,
  });

  useEffect(() => {
    const handleKey = (e: KeyboardEvent) => {
      if (us.kind !== "downloading" && e.key === "Escape" && !document.querySelector(".combo.open, .help-pop, .kbd.recording")) onClose();
    };
    window.addEventListener("keydown", handleKey, true);
    return () => window.removeEventListener("keydown", handleKey, true);
  }, [onClose, us.kind]);

  return (
    <div className="scrim" onPointerDown={(e) => e.target === e.currentTarget && us.kind !== "downloading" && onClose()}>
      <div ref={dialog} className="dialog settings acrylic" role="dialog" aria-modal="true" aria-labelledby="settings-title">
        <header className="settings-head">
          <h2 id="settings-title">设置</h2>
          <p className="key-feedback" role="status">{snipNote || (snipRec !== null ? "按键替换，Backspace 清空，Esc 取消" : "")}</p>
          {onWelcome && (
            <button className="settings-welcome" disabled={us.kind === "downloading"} onClick={onWelcome}>
              欢迎页
            </button>
          )}
          <button className="icon-btn" disabled={us.kind === "downloading"} onClick={onClose} aria-label="关闭设置" data-tip="关闭 (Esc)">
            <X size={16} strokeWidth={2} />
          </button>
        </header>

        <div role="tablist" aria-label="设置分类" className="settings-tabs">
          {tabs.map(({ id, icon: Icon, label }, i) => (
            <button key={id} id={`tab-${id}`} role="tab" aria-selected={page === id} tabIndex={page === id ? 0 : -1}
              aria-controls={`panel-${id}`} onClick={e => { e.currentTarget.focus(); switchPage(id); }}
              onKeyDown={e => {
                const next = e.key === "Home" ? 0 : e.key === "End" ? tabs.length - 1 :
                  e.key === "ArrowLeft" ? (i + tabs.length - 1) % tabs.length : e.key === "ArrowRight" ? (i + 1) % tabs.length : -1;
                if (next < 0) return;
                e.preventDefault();
                switchPage(tabs[next].id);
                e.currentTarget.parentElement?.querySelectorAll("button")[next].focus();
              }}
            >
              <Icon size={16} aria-hidden="true" />{label}
            </button>
          ))}
        </div>
        <div {...panel("general")}>
          {prefs.available && (
            <section className="settings-sec">
              <h3>启动与常驻</h3>
              <div className="sc-card">
                <label className="switch-row">
                  <span>开机时自动启动</span>
                  <input type="checkbox" role="switch" checked={prefs.autostart} onChange={(e) => prefs.set("autostart", e.target.checked)} />
                </label>
                <div className="switch-row stacked">
                  <label className="switch-line">
                    <span>
                      在系统托盘显示图标
                      <Help>隐藏图标后，快捷键仍然可用。</Help>
                    </span>
                    <input type="checkbox" role="switch" checked={prefs.tray} onChange={(e) => prefs.set("tray", e.target.checked)} />
                  </label>
                  {!prefs.tray && (
                    <div className="addon">
                      <small>程序仍在后台运行</small>
                      <button className="btn small" onClick={onQuit}>
                        退出猫猫藏藏
                      </button>
                    </div>
                  )}
                </div>
              </div>
            </section>
          )}

          <section className="settings-sec">
            <h3>导出</h3>
            <div className="sc-card">
              <label className="switch-row">
                <span>
                  移除照片元数据
                  <Help>移除拍摄位置、时间和相机信息。</Help>
                </span>
                <input type="checkbox" role="switch" checked={stripExif} onChange={(e) => onStripExif(e.target.checked)} />
              </label>
            </div>
          </section>

          {prefs.available && (
            <section className="settings-sec" ref={updateSec}>
              <h3>软件更新</h3>
              <div className="sc-card">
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
                          disabled={background?.kind === "fetching"}
                          onClick={() => {
                            if (unsaved > 0 && !confirmUpdate) setConfirmUpdate(true);
                            else void upd.install(release, unsaved);
                          }}
                        >
                          {confirmUpdate ? "仍然更新" : us.kind === "error" ? "重试" : background?.kind === "ready" ? "重启安装" : "立即更新"}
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
                  {confirmUpdate && unsaved > 0 && release && us.kind !== "downloading" && <small className="warn">{unsaved} 个文件尚未导出，重启将丢失修改。</small>}
                  {us.kind === "error" && <small className="warn">{us.message}</small>}
                </div>
                <label className="switch-row">
                  <span>
                    自动检查更新
                    <Help>仅提醒时每天检查一次。开启后台自动安装后会定期复查。</Help>
                  </span>
                  <input aria-label="自动检查更新" type="checkbox" role="switch" checked={prefs.autoUpdate} onChange={(e) => prefs.set("autoUpdate", e.target.checked)} />
                </label>
                <label className="switch-row">
                  <span>
                    后台自动安装
                    <Help>发现新版后自动下载，托盘空闲时安装。</Help>
                  </span>
                  <input aria-label="后台自动安装" type="checkbox" role="switch" checked={prefs.backgroundInstall} onChange={(e) => prefs.set("backgroundInstall", e.target.checked)} />
                </label>
              </div>
            </section>
          )}
        </div>
        <div {...panel("record")}>
          {snip.available && prefs.available && (
            <section className="settings-sec">
              <h3>视频与声音</h3>
              <div className="sc-card">
                <div className="switch-row">
                  <span>
                    录屏画质
                    <Help>2K 为 2560 × 1440。较小选区保留原尺寸，实际帧率和体积取决于屏幕与编码器。</Help>
                  </span>
                  <span className="rec-pick">
                    <Combo ariaLabel="录屏画质" value={profiles[prefs.recQuality] ?? profiles[1] ?? ""} options={profiles}
                      format={profileLabel} onChange={(v) => prefs.setRecord({ recQuality: profiles.indexOf(v) })} />
                  </span>
                </div>
                <div className="switch-row">
                  <span>声音</span>
                  <span className="rec-pick">
                    <Combo
                      ariaLabel="录屏声音"
                      value={REC_SOUND[(prefs.recSystem ? 1 : 0) + (prefs.recMic ? 2 : 0)]}
                      options={REC_SOUND}
                      onChange={(v) => {
                        const i = Math.max(0, REC_SOUND.indexOf(v));
                        prefs.setRecord({ recSystem: (i & 1) !== 0, recMic: (i & 2) !== 0 });
                      }}
                    />
                  </span>
                </div>
                <div className="switch-row">
                  <span>
                    鼠标指针
                    <Help>单独录制窗口时不显示点击效果。</Help>
                  </span>
                  <span className="rec-pick">
                    <Combo ariaLabel="录屏鼠标" value={REC_CURSOR[prefs.recCursor] ?? REC_CURSOR[0]} options={REC_CURSOR} onChange={(v) => prefs.setRecord({ recCursor: Math.max(0, REC_CURSOR.indexOf(v)) })} />
                  </span>
                </div>
                <div className="switch-row">
                  <span>倒计时</span>
                  <span className="rec-pick">
                    <Combo
                      ariaLabel="录屏倒计时"
                      value={(REC_COUNTDOWN.find(([n]) => n === prefs.recCountdown) ?? REC_COUNTDOWN[0])[1]}
                      options={REC_COUNTDOWN.map(([, t]) => t)}
                      onChange={(v) => prefs.setRecord({ recCountdown: (REC_COUNTDOWN.find(([, t]) => t === v) ?? REC_COUNTDOWN[0])[0] })}
                    />
                  </span>
                </div>
                <div className="switch-row">
                  <span>保存位置</span>
                  <span className="rec-pick">
                    <Combo
                      ariaLabel={`录屏保存位置：${prefs.recDir}`}
                      value={shortPath(prefs.recDir)}
                      options={prefs.recDirCustom ? [REC_DIR_OPEN, REC_DIR_CHANGE, REC_DIR_RESET] : [REC_DIR_OPEN, REC_DIR_CHANGE]}
                      onChange={(v) => (v === REC_DIR_OPEN ? prefs.openRecordDir() : v === REC_DIR_CHANGE ? prefs.pickRecordDir() : v === REC_DIR_RESET && prefs.resetRecordDir())}
                    />
                  </span>
                </div>
                {prefs.recMessage && <small className="warn">{prefs.recMessage}</small>}
              </div>
            </section>
          )}
        </div>
        <div {...panel("translate")}>
          {translationOpened && <TranslateSettings />}
        </div>
        <div {...panel("keys")}>
          <section className="settings-sec">
            <div className="sec-head">
              <h3>全局快捷键</h3>
              <button className="reset-keys" aria-label="恢复全部默认快捷键"
                disabled={!globals.every(h => h.available) || (defaultTools && defaultGlobals)}
                onClick={resetKeys}>恢复默认</button>
            </div>
            <div className="sc-card">
              <SnipKey hotkey={snip} other={selection} label="截图">
                截图 / 录屏
                <Help>{prefs.snipKeys[4] ? `按 ${snipKey(4)} 录全屏，也可先选窗口或区域。` : "选中窗口或区域后点击录屏。"}</Help>
              </SnipKey>
              <SnipKey hotkey={selection} other={snip} label="划词翻译">
                划词翻译
              </SnipKey>
              {prefs.available && (
                <div className="switch-row stacked">
                  <label className="switch-line">
                    <span>
                      管理员窗口快捷键
                      <Help>首次开启需授权快捷键助手，主程序仍以普通权限运行。</Help>
                    </span>
                    <input type="checkbox" role="switch" checked={prefs.adminHotkeys} disabled={prefs.adminBusy} onChange={(e) => prefs.setAdminHotkeys(e.target.checked)} />
                  </label>
                  {prefs.adminBusy && <small>{prefs.adminHotkeys ? "正在关闭…" : "等待授权…"}</small>}
                  {!prefs.adminBusy && prefs.adminMessage && <small className="warn">{prefs.adminMessage}</small>}
                </div>
              )}
            </div>
          </section>
          <section className="settings-sec">
              <h3>截图功能键</h3>
              <div className="sc-card sc-list">
                {toolKeys.map(([i, label, Icon]) => {
                  const title = SNIP_KEY_TITLES[i];
                  return (
                    <div key={title} className="sc-row">
                      <span><Icon size={16} aria-hidden="true" />{label}</span>
                      <button className={snipRec === i ? "kbd recording" : "kbd"}
                        onClick={() => { setSnipNote(null); setSnipRec(snipRec === i ? null : i); }}
                        onBlur={() => { if (snipRec === i) cancelKey(); }}
                        data-tip="按新键替换，Backspace 清空，Esc 取消"
                        aria-label={snipRec === i ? `为${title}按下字母或数字，Esc 取消` : `${title}，${prefs.snipKeys[i] ? snipKey(i) : "未设置"}`}
                      >
                        {snipRec === i ? "…" : snipKey(i)}
                      </button>
                    </div>
                  );
                })}
              </div>
          </section>
        </div>
        {prefs.message && <small className="warn" role="alert">{prefs.message}</small>}
      </div>
    </div>
  );
}
