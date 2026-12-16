import { Camera, EyeOff, Languages } from "lucide-react";
import { useEffect } from "react";
import appIcon from "../assets/app-icon.png";
import type { AppPrefs } from "../lib/appPrefs";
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
  const done = () => {
    try {
      localStorage.setItem(SEEN, "1");
    } catch {
      /* shown again next time */
    }
    onClose();
  };
  // Esc closes it, as the other dialogs (unless a shortcut is being recorded in it).
  useEffect(() => {
    const key = (e: KeyboardEvent) => e.key === "Escape" && !document.querySelector(".kbd.recording") && done();
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  });
  const [ocr, translate, , , , edit, mask] = prefs.snipKeys.map(code => String.fromCharCode(code));
  const features = [
    { icon: <Camera size={17} strokeWidth={2} />, title: "截图", text: `Enter 复制，${edit} 精修` },
    { icon: <EyeOff size={17} strokeWidth={2} />, title: "自动打码", text: `按 ${mask} 在本机识别敏感信息` },
    { icon: <Languages size={17} strokeWidth={2} />, title: "识别与翻译", text: `按 ${ocr} 识别文字和表格，${translate} 翻译` },
  ];
  return (
    <div className="scrim">
      <div className="dialog welcome acrylic soft-scroll" role="dialog" aria-modal="true" aria-labelledby="welcome-title">
        <header className="welcome-head">
          <img src={appIcon} alt="" width={56} height={56} draggable={false} />
          <h2 id="welcome-title">欢迎使用猫猫藏藏</h2>
        </header>
        <ul className="welcome-features">
          {features.map((f) => (
            <li key={f.title}>
              <i>{f.icon}</i>
              <span>
                <b>{f.title}</b>
                <small>{f.text}</small>
              </span>
            </li>
          ))}
        </ul>
        <div className="sc-card">
          <SnipKey compact>截图 / 录屏快捷键</SnipKey>
          {prefs.available && (
            <>
              <label className="switch-row">
                <span>开机时自动启动</span>
                <input type="checkbox" role="switch" checked={prefs.autostart} onChange={(e) => prefs.set("autostart", e.target.checked)} />
              </label>
              <label className="switch-row">
                <span>在系统托盘显示图标</span>
                <input type="checkbox" role="switch" checked={prefs.tray} onChange={(e) => prefs.set("tray", e.target.checked)} />
              </label>
            </>
          )}
        </div>
        <footer className="welcome-foot">
          <button className="btn primary" onClick={done} autoFocus>
            开始使用
          </button>
        </footer>
      </div>
    </div>
  );
}
