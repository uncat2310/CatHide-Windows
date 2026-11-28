import { ClipboardPaste, Folder } from "lucide-react";
import appIcon from "../assets/app-icon.png";
import { Glass } from "./Glass";

/** Home screen, laid out like emptyDropView in ContentView.swift. */
export function EmptyState({ dropping, onOpen, onPaste }: { dropping: boolean; onOpen: () => void; onPaste: () => void }) {
  return (
    <div className="home">
      <img className={dropping ? "home-icon drop" : "home-icon"} src={appIcon} alt="" width={84} height={84} draggable={false} />
      <div className="home-text">
        <h1>{dropping ? "松开即可导入" : "拖放图片、PDF 或文件夹到此处开始打码"}</h1>
        <p>支持图片和 PDF，可以一次拖入多个文件或整个文件夹</p>
      </div>
      <div className="home-buttons">
        <Glass className="glass-btn-wrap" frost={0.2} shadow={0.55}>
          <button className="glass-btn" onClick={onOpen}>
            <Folder size={14} strokeWidth={2} fill="currentColor" className="accent" />
            <span>打开文件…</span>
          </button>
        </Glass>
        <Glass className="glass-btn-wrap" frost={0.2} shadow={0.55}>
          <button className="glass-btn" onClick={onPaste}>
            <ClipboardPaste size={14} strokeWidth={2} className="muted" />
            <span>粘贴剪贴板</span>
          </button>
        </Glass>
      </div>
    </div>
  );
}
