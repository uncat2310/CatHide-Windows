import { Dialog } from "./Dialog";

/** Append to or replace the open list when more images are dropped (Mac confirmationDialog). */
export function DropChoice({ count, onAppend, onReplace, onCancel }: { count: number; onAppend: () => void; onReplace: () => void; onCancel: () => void }) {
  return (
    <Dialog title="当前已有打开的图片" message={`是否将新拖入的 ${count} 张图片追加到当前队列，还是直接替换？`} onCancel={onCancel}>
      <button className="btn primary" autoFocus onClick={onAppend}>
        追加到当前列表
      </button>
      <button className="btn danger" onClick={onReplace}>
        替换为新图片
      </button>
      <button className="btn" onClick={onCancel}>
        取消
      </button>
    </Dialog>
  );
}
