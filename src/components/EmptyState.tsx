import { Clipboard, Folder, ScanLine } from "lucide-react";
import appIcon from "../assets/app-icon.png";
import { MOD } from "../lib/platform";
import { useSnipHotkey } from "../lib/snipHotkey";

interface Props {
  dropping: boolean;
  onOpen: () => void;
  onPaste: () => void;
  onCapture?: () => void;
}

export function EmptyState({ dropping, onOpen, onPaste, onCapture }: Props) {
  const hotkey = useSnipHotkey();
  const captureHint = hotkey.enabled && hotkey.ok ? `截图、长截图或录屏 (${hotkey.label})` : "截图、长截图或录屏";
  return (
    <div className="home">
      <img className={dropping ? "home-icon drop" : "home-icon"} src={appIcon} alt="" width={88} height={88} draggable={false} />
      <div className="home-text">
        <h1>{dropping ? "松开导入" : "猫猫藏藏"}</h1>
        <p>拖入图片、PDF 或文件夹</p>
      </div>
      <div className="home-buttons acrylic" role="group" aria-label="开始操作">
        <button onClick={onOpen} aria-label="打开文件" data-tip={`打开文件 (${MOD}O)`}>
          <Folder size={16} /><span>打开</span>
        </button>
        <button onClick={onPaste} aria-label="粘贴图片" data-tip={`粘贴图片 (${MOD}V)`}>
          <Clipboard size={16} /><span>粘贴</span>
        </button>
        {onCapture && (
          <button onClick={onCapture} aria-label="截图" data-tip={captureHint}>
            <ScanLine size={16} /><span>截图</span>
          </button>
        )}
      </div>
    </div>
  );
}
