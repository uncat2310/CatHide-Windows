import { Keyboard, Languages, RotateCcw, Settings2, Video, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { assignSnipKey, SNIP_KEY_DEFAULTS, SNIP_KEY_TITLES } from "../lib/shortcuts";
import type { AppPrefs } from "../lib/appPrefs";
import { TranslateSettings } from "./TranslateSettings";
import { Help } from "./Help";
import { SnipKey } from "./SnipKey";
import { openPage, sizeMB, useUpdate } from "../lib/update";
import { useSnipHotkey } from "../lib/snipHotkey";
import { Combo } from "./Combo";

const REC_QUALITY = ["小文件 · 每分钟约 8 MB", "标准 · 每分钟约 19 MB", "清晰 · 60 帧 · 每分钟约 38 MB", "2K · 60 帧 · 每分钟约 60 MB", "2K · 120 帧 · 每分钟约 90 MB"];
/** Index: 1 = system sound, 2 = microphone. */
const REC_SOUND = ["不录声音", "只录系统声音", "只录麦克风", "系统声音和麦克风"];
const REC_COUNTDOWN: [number, string][] = [[0, "不倒计时"], [3, "3 秒"], [5, "5 秒"], [10, "10 秒"]];
const REC_CURSOR = ["显示鼠标指针", "显示指针和点击效果", "不显示鼠标指针"];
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
  onClose: () => void;
}

const pages = [
  { id: "general", label: "常规", icon: Settings2 },
  { id: "keys", label: "快捷键", icon: Keyboard },
  { id: "record", label: "录屏", icon: Video },
  { id: "translate", label: "翻译", icon: Languages },
] as const;
type Page = typeof pages[number]["id"];

const keyGroups = [
  { label: "截图与精修共用", indices: [0, 1, 6] },
  { label: "仅截图", indices: [2, 3, 4, 5] },
];

export function SettingsDialog({ prefs, stripExif, onStripExif, onQuit, unsaved, focusUpdate, onWelcome, onClose }: Props) {
  const [page, setPage] = useState<Page>("general");
  const [translationOpened, setTranslationOpened] = useState(false);
  const dialog = useRef<HTMLDivElement>(null);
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
      ? "正在检查…"
      : us.kind === "latest"
        ? "已是最新版本。"
        : us.kind === "available"
          ? `发现新版本 ${us.release.version}（${sizeMB(us.release.exe_size)}），更新后自动重启`
          : us.kind === "downloading"
            ? `正在下载 ${us.release.version}：${sizeMB(us.done)} / ${sizeMB(us.total)}`
            : null;
  useEffect(() => {
    const prior = document.activeElement;
    dialog.current?.querySelector<HTMLElement>('[aria-selected="true"]')?.focus({ preventScroll: true });
    return () => { if (prior instanceof HTMLElement) prior.focus({ preventScroll: true }); };
  }, []);

  // The screenshot overlay's keys: which one is waiting for a key, and what happened.
  const [snipRec, setSnipRec] = useState<number | null>(null);
  const [snipNote, setSnipNote] = useState<string | null>(null);
  const keyName = (code: number) => String.fromCharCode(code);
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
      if (e.key === "Escape") return cancelKey();
      if (["Control", "Shift", "Alt", "Meta"].includes(e.key)) return;
      const m = /^(?:Key([A-Z])|Digit([0-9]))$/.exec(e.code);
      if (!m || e.ctrlKey || e.altKey || e.metaKey || e.shiftKey) {
        setSnipNote("请按一个字母或数字，不用组合键。按 Esc 取消。");
        return;
      }
      assign(snipRec, (m[1] ?? m[2]).charCodeAt(0));
    };
    window.addEventListener("keydown", key, true);
    return () => window.removeEventListener("keydown", key, true);
  }, [snipRec, prefs]);
  const snipKey = (i: number) => keyName(prefs.snipKeys[i] ?? SNIP_KEY_DEFAULTS[i]);
  const snip = useSnipHotkey();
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
      if (e.key === "Tab" && dialog.current) {
        const items = [...dialog.current.querySelectorAll<HTMLElement>(":is(button, input, [tabindex]):not(:disabled, [tabindex='-1'])")]
          .filter(el => el.getClientRects().length);
        const first = items[0], last = items[items.length - 1];
        if (document.activeElement === (e.shiftKey ? first : last)) {
          e.preventDefault();
          (e.shiftKey ? last : first)?.focus();
        }
      }
      if (e.key === "Escape" && !document.querySelector(".combo.open, .help-pop, .kbd.recording")) onClose();
    };
    window.addEventListener("keydown", handleKey, true);
    return () => window.removeEventListener("keydown", handleKey, true);
  }, [onClose]);

  return (
    <div className="scrim" onPointerDown={(e) => e.target === e.currentTarget && onClose()}>
      <div ref={dialog} className="dialog settings acrylic" role="dialog" aria-modal="true" aria-labelledby="settings-title">
        <header className="settings-head">
          <h2 id="settings-title">设置</h2>
          <p className="key-feedback" role="status">{snipNote || (snipRec !== null ? "按一个字母或数字，Esc 取消" : "")}</p>
          {onWelcome && (
            <button className="btn small link" onClick={onWelcome}>
              欢迎页
            </button>
          )}
          <button className="icon-btn" onClick={onClose} aria-label="关闭设置" data-tip="关闭 (Esc)">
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
          <section className="settings-sec">
            <h3>导出</h3>
            <div className="sc-card">
              <label className="switch-row">
                <span>
                  导出时清除位置等照片信息
                  <Help>清除 EXIF / GPS 等元数据，防止照片泄露拍摄位置。关闭后，从文件打开的图片导出时会保留相机、拍摄时间和位置（方向已自动校正）。</Help>
                </span>
                <input type="checkbox" role="switch" checked={stripExif} onChange={(e) => onStripExif(e.target.checked)} />
              </label>
            </div>
          </section>

          {prefs.available && (
            <section className="settings-sec">
              <h3>启动与常驻</h3>
              <div className="sc-card">
                <label className="switch-row">
                  <span>
                    开机时自动启动
                    <Help>登录 Windows 后在后台启动，不弹出窗口，随时可以按快捷键截图。</Help>
                  </span>
                  <input type="checkbox" role="switch" checked={prefs.autostart} onChange={(e) => prefs.set("autostart", e.target.checked)} />
                </label>
                <div className="switch-row stacked">
                  <label className="switch-line">
                    <span>
                      在系统托盘显示图标
                      <Help>系统托盘就是任务栏右下角、时钟旁边那排小图标。关掉窗口后猫猫藏藏留在这里，几乎不占内存，右键图标可以截图或退出。隐藏图标后它仍在后台，快捷键照常可用；再次打开猫猫藏藏就能回到窗口。</Help>
                    </span>
                    <input type="checkbox" role="switch" checked={prefs.tray} onChange={(e) => prefs.set("tray", e.target.checked)} />
                  </label>
                  {!prefs.tray && (
                    <div className="addon">
                      <small>图标已隐藏，猫猫藏藏在后台运行</small>
                      <button className="btn small" onClick={onQuit}>
                        退出猫猫藏藏
                      </button>
                    </div>
                  )}
                </div>
              </div>
            </section>
          )}

          {prefs.available && (
            <section className="settings-sec" ref={updateSec}>
              <h3>更新</h3>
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
                  {confirmUpdate && us.kind === "available" && <small className="warn">有 {unsaved} 个文件的修改还没导出，更新重启后会丢失。</small>}
                  {us.kind === "error" && <small className="warn">{us.message}</small>}
                </div>
                <label className="switch-row">
                  <span>
                    自动检查更新
                    <Help>每天最多查一次 GitHub 上的最新版本，有新版本时提醒你。只读取公开的版本信息，不发送任何个人信息。</Help>
                  </span>
                  <input type="checkbox" role="switch" checked={prefs.autoUpdate} onChange={(e) => prefs.set("autoUpdate", e.target.checked)} />
                </label>
              </div>
            </section>
          )}
        </div>
        <div {...panel("record")}>
          {snip.available && prefs.available && (
            <section className="settings-sec">
              <h3>录制选项</h3>
              <div className="sc-card">
                <div className="switch-row">
                  <span>
                    画质
                    <Help>{`按截图 / 录屏快捷键后：框选区域再按 ${snipKey(4)} 录这块区域；点一下某个窗口再按 ${snipKey(4)} 只录这个窗口（被别的窗口挡住也照样录，窗口关掉就自动结束）；什么都不选直接按 ${snipKey(4)} 录整个屏幕。点「完成」结束，录制中照样能截图演示，截图界面里再按 ${snipKey(4)} 也能结束。视频自动复制，可以直接粘贴发到微信。小文件最大 720p，标准和清晰最大 1080p，2K 最大 1440p；帧率不会超过屏幕的刷新率（60Hz 屏幕选 120 帧也按 60 帧录）。画面不怎么动时，文件比这里写的小得多。发微信用「标准」就够清楚。`}</Help>
                  </span>
                  <span className="rec-pick">
                    <Combo ariaLabel="录屏画质" value={REC_QUALITY[prefs.recQuality] ?? REC_QUALITY[1]} options={REC_QUALITY} onChange={(v) => prefs.setRecord({ recQuality: Math.max(0, REC_QUALITY.indexOf(v)) })} />
                  </span>
                </div>
                <div className="switch-row">
                  <span>
                    声音
                    <Help>系统声音是电脑正在播放的声音（视频、游戏、通话里对方的声音），麦克风是你说的话。</Help>
                  </span>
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
                    鼠标
                    <Help>点击效果会在每次按下鼠标的地方画一个圆圈，方便看清点了哪里；只录一个窗口时不显示点击效果。</Help>
                  </span>
                  <span className="rec-pick">
                    <Combo ariaLabel="录屏鼠标" value={REC_CURSOR[prefs.recCursor] ?? REC_CURSOR[0]} options={REC_CURSOR} onChange={(v) => prefs.setRecord({ recCursor: Math.max(0, REC_CURSOR.indexOf(v)) })} />
                  </span>
                </div>
                <div className="switch-row">
                  <span>
                    倒计时
                    <Help>开始录屏前先倒数几秒，留时间准备；倒数时点「取消」就不录了。</Help>
                  </span>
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
                  <span>
                    保存位置
                    <Help>录好的视频存在这个文件夹。点开可以在资源管理器里打开它，或换到别的文件夹、别的盘；托盘图标的右键菜单里也能直接「打开录屏文件夹」。</Help>
                  </span>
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
            <h3>全局快捷键</h3>
            <div className="sc-card">
              <SnipKey>
                截图 / 录屏
                <Help>{`在任何地方按下即可框选截图。框选后可以标注、复制、保存，按 ${snipKey(6)} 在本机自动打码，检查后按 Enter 复制，按 ${snipKey(0)} 识别文字、按 ${snipKey(1)} 把译文直接替换到截图里，按 ${snipKey(4)} 录屏，按 ${snipKey(5)} 送进这里精修。`}</Help>
              </SnipKey>
              <SnipKey kind="select">
                划词翻译
                <Help>在网页、文档、聊天里选中文字后按下，鼠标旁边弹出译文。能选中的文字用它比截图翻译更准、更快。</Help>
              </SnipKey>
              {prefs.available && (
                <div className="switch-row stacked">
                  <label className="switch-line">
                    <span>
                      在管理员窗口里也能用快捷键
                      <Help>任务管理器这类以管理员身份运行的窗口在最前面时，Windows 会拦下 F1 这种不带 Ctrl、Alt、Win 的快捷键，按了没反应。打开后需要授权一次管理员权限，之后由一个小的后台助手代收快捷键，开机自启也不会再询问；猫猫藏藏本身仍以普通权限运行。用 Ctrl 或 Alt 组合键时不需要打开。</Help>
                    </span>
                    <input type="checkbox" role="switch" checked={prefs.adminHotkeys} disabled={prefs.adminBusy} onChange={(e) => prefs.setAdminHotkeys(e.target.checked)} />
                  </label>
                  {prefs.adminBusy && <small>{prefs.adminHotkeys ? "正在关闭…" : "请在弹出的窗口里允许…"}</small>}
                  {!prefs.adminBusy && prefs.adminMessage && <small className="warn">{prefs.adminMessage}</small>}
                </div>
              )}
            </div>
          </section>
          {keyGroups.map(({ label, indices }, group) => (
            <section className="settings-sec" key={label}>
              <div className="sec-head">
                <h3>{label}{group === 0 && <Help>点击按键后，按一个字母或数字，Esc 取消。识别文字、翻译和自动打码在截图与精修中共用。自动打码只在本机识别，图片不会上传。精修中的 B、R、E 分别用于涂抹、框选和橡皮擦。</Help>}</h3>
                {group === 0 && (
                  <button className="btn small link"
                    disabled={prefs.snipKeys.every((k, i) => k === SNIP_KEY_DEFAULTS[i])}
                    onClick={() => {
                      setSnipRec(null);
                      prefs.setSnipKeys(SNIP_KEY_DEFAULTS);
                      setSnipNote(null);
                    }}
                  >
                    恢复全部功能键
                  </button>
                )}
              </div>
              <div className="sc-card sc-list">
                {indices.map(i => {
                  const title = SNIP_KEY_TITLES[i];
                  const custom = prefs.snipKeys[i] !== SNIP_KEY_DEFAULTS[i];
                  return (
                    <div key={title} className="sc-row">
                      <span>{title}</span>
                      <button className={snipRec === i ? "kbd recording" : "kbd"}
                        onClick={() => { setSnipNote(null); setSnipRec(snipRec === i ? null : i); }}
                        onBlur={() => { if (snipRec === i) cancelKey(); }}
                        aria-label={snipRec === i ? `为${title}按下字母或数字，Esc 取消` : `${title}：${snipKey(i)}，点击修改`}
                      >
                        {snipRec === i ? "请按键…" : snipKey(i)}
                      </button>
                      <button
                        className="icon-btn"
                        disabled={!custom}
                        onClick={() => assign(i, SNIP_KEY_DEFAULTS[i])}
                        aria-label={`恢复「${title}」的默认按键`}
                        data-tip={`恢复默认（${keyName(SNIP_KEY_DEFAULTS[i])}）`}
                      >
                        <RotateCcw size={13} strokeWidth={2} />
                      </button>
                    </div>
                  );
                })}
              </div>
            </section>
          ))}
        </div>
        {prefs.message && <small className="warn" role="alert">{prefs.message}</small>}
      </div>
    </div>
  );
}
