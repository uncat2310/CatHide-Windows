import { Camera, EyeOff, Languages, Minimize2 } from "lucide-react";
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
    { icon: <Camera size={17} strokeWidth={2} />, title: "按快捷键截图", text: `框选区域或点选窗口，按 Enter 复制，按 ${edit} 进入精修。` },
    { icon: <EyeOff size={17} strokeWidth={2} />, title: "打码与自动识别", text: `截图或精修时按 ${mask}，在本机查找手机号、地址和二维码等。` },
    { icon: <Languages size={17} strokeWidth={2} />, title: "识别文字与翻译", text: `按 ${ocr} 提取文字，按 ${translate} 翻译。可在设置里更换翻译服务。` },
    { icon: <Minimize2 size={17} strokeWidth={2} />, title: "智能压缩", text: "导出前比较文件大小和尺寸，选择是否缩小图片。" },
  ];
  return (
    <div className="scrim">
      <div className="dialog welcome acrylic soft-scroll" role="dialog" aria-modal="true" aria-labelledby="welcome-title">
        <header className="welcome-head">
          <img src={appIcon} alt="" width={56} height={56} draggable={false} />
          <span>
            <h2 id="welcome-title">欢迎使用猫猫藏藏</h2>
            <small>截图和自动打码都在本机完成。</small>
          </span>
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
                <span>关掉窗口后留在系统托盘</span>
                <input type="checkbox" role="switch" checked={prefs.tray} onChange={(e) => prefs.set("tray", e.target.checked)} />
              </label>
            </>
          )}
        </div>
        <footer className="welcome-foot">
          <small>之后都可以在设置里修改。</small>
          <button className="btn primary" onClick={done} autoFocus>
            开始使用
          </button>
        </footer>
      </div>
    </div>
  );
}
