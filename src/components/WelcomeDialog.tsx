import { SNIP_KEY_TITLES } from "../lib/shortcuts";
import { useDialogFocus } from "../lib/useDialogFocus";
import appIcon from "../assets/app-icon.png";
import type { AppPrefs } from "../lib/appPrefs";
import { useSnipHotkey } from "../lib/snipHotkey";
import { SnipKey } from "./SnipKey";

const SEEN = "catHide.welcomeSeen.v1";

/** First start (and 设置 →「欢迎页」): what CatHide does, and the few switches worth setting now. */
export function shouldWelcome() {
  try {
    return !localStorage.getItem(SEEN);
  } catch {
    return false;
  }
}

export function WelcomeDialog({ prefs, onClose }: { prefs: AppPrefs; onClose: () => void }) {
  const hotkey = useSnipHotkey();
  const dialog = useDialogFocus<HTMLDialogElement>(".btn.primary");
  const done = () => {
    try {
      localStorage.setItem(SEEN, "1");
    } catch {
      /* shown again next time */
    }
    onClose();
  };
  const features = [6, 0, 1, 5].map(i => [
    prefs.snipKeys[i] ? String.fromCharCode(prefs.snipKeys[i]) : "", SNIP_KEY_TITLES[i],
  ]);
  return (
      <dialog ref={dialog} className="dialog welcome acrylic soft-scroll" aria-labelledby="welcome-title"
        onCancel={(e) => {
          e.preventDefault();
          if (!dialog.current?.querySelector(".kbd.recording")) done();
        }}>
        <header className="welcome-head">
          <img src={appIcon} alt="" width={56} height={56} draggable={false} />
          <div>
            <h2 id="welcome-title">欢迎使用猫猫藏藏</h2>
            <div className="welcome-keys">
              <span>框选后</span>
              {features.map(([key, title]) => (
                <span key={title}>{key && <kbd>{key}</kbd>}{title}</span>
              ))}
            </div>
          </div>
        </header>
        <div className="sc-card">
          <SnipKey hotkey={hotkey} label="截图">截图快捷键</SnipKey>
          {prefs.available && (
            <>
              <label className="switch-row">
                <span>开机启动</span>
                <input type="checkbox" role="switch" checked={prefs.autostart} onChange={(e) => prefs.set("autostart", e.target.checked)} />
              </label>
              <label className="switch-row">
                <span>常驻系统托盘</span>
                <input type="checkbox" role="switch" checked={prefs.tray} onChange={(e) => prefs.set("tray", e.target.checked)} />
              </label>
            </>
          )}
        </div>
        <footer className="welcome-foot">
          <button className="btn primary" onClick={done}>
            开始使用
          </button>
        </footer>
      </dialog>
  );
}
