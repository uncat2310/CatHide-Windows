import { ClipboardPaste, Folder } from "lucide-react";
import appIcon from "../assets/app-icon.png";

/** Home screen, laid out like emptyDropView in ContentView.swift. */
export function EmptyState({ dropping, onOpen, onPaste }: { dropping: boolean; onOpen: () => void; onPaste: () => void }) {
  return (
    <div className="home">
      <img className={dropping ? "home-icon drop" : "home-icon"} src={appIcon} alt="" width={84} height={84} draggable={false} />
      <div className="home-text">
        <h1>{dropping ? "松开即可导入" : "拖入文件开始打码"}</h1>
        <p>支持图片和 PDF，也可以一次拖入整个文件夹</p>
      </div>
      <div className="home-buttons">
        <div className="glass-btn-wrap acrylic">
          <button className="glass-btn" onClick={onOpen}>
            <Folder size={14} strokeWidth={2} fill="currentColor" className="accent" />
            <span>打开文件</span><kbd>Ctrl+O</kbd>
          </button>
        </div>
        <div className="glass-btn-wrap acrylic">
          <button className="glass-btn" onClick={onPaste}>
            <ClipboardPaste size={14} strokeWidth={2} className="muted" />
            <span>粘贴图片</span><kbd>Ctrl+V</kbd>
          </button>
        </div>
      </div>
    </div>
  );
}
