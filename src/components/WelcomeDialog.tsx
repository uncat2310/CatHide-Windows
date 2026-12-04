import { Camera, EyeOff, Languages, Minimize2 } from "lucide-react";
import { useEffect } from "react";
import appIcon from "../assets/app-icon.png";
import { useAppPrefs } from "../lib/appPrefs";
import { Glass } from "./Glass";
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

export function WelcomeDialog({ plain, onClose }: { plain?: boolean; onClose: () => void }) {
  const prefs = useAppPrefs();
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
  const features = [
    { icon: <Camera size={17} strokeWidth={2} />, title: "按快捷键截图", text: "框选区域或点选窗口，回车复制；O 识别文字，T 翻译。" },
    { icon: <EyeOff size={17} strokeWidth={2} />, title: "打码与自动识别", text: "拖入图片或 PDF，一键找出手机号、地址、二维码等。" },
    { icon: <Languages size={17} strokeWidth={2} />, title: "识别文字与翻译", text: "文字在本机识别，默认用免费的翻译服务。" },
    { icon: <Minimize2 size={17} strokeWidth={2} />, title: "智能压缩", text: "发图更小，看起来不变。" },
  ];
  return (
    <div className="scrim">
      <Glass className="dialog welcome" radius={20} frost={0.8} plain={plain} role="dialog" aria-labelledby="welcome-title">
        <header className="welcome-head">
          <img src={appIcon} alt="" width={56} height={56} draggable={false} />
          <span>
            <h2 id="welcome-title">欢迎使用猫猫藏藏</h2>
            <small>截图、打码、识别文字，图片全部在本机处理。</small>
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
        <div className="settings-sec">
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
      </Glass>
    </div>
  );
}
