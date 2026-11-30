import { Copy, Languages, X } from "lucide-react";
import type { Translated } from "../lib/translate";
import { Glass } from "./Glass";

export type TranslateView = { kind: "busy"; title: string } | { kind: "done"; result: Translated } | { kind: "error"; message: string };

interface Props {
  view: TranslateView;
  onCopy: (text: string) => void;
  onClose: () => void;
}

/** 翻译 result beside the image: the recognised text on top, the translation below it. */
export function TranslatePanel({ view, onCopy, onClose }: Props) {
  return (
    <Glass className="translate-panel" radius={18} frost={0.5} role="dialog" aria-label="翻译">
      <header>
        <Languages size={15} strokeWidth={2} />
        <span>{view.kind === "done" ? `翻译为${view.result.target}` : view.kind === "busy" ? view.title : "翻译没有完成"}</span>
        {view.kind === "done" && <small>{view.result.provider}</small>}
        <button className="icon-btn" onClick={onClose} aria-label="关闭" data-tip="关闭 (Esc)">
          <X size={14} strokeWidth={2} />
        </button>
      </header>
      {view.kind === "busy" && <div className="tp-busy" aria-busy="true" />}
      {view.kind === "error" && <p className="tp-error">{view.message}</p>}
      {view.kind === "done" && (
        <>
          <div className="tp-scroll">
            <p className="tp-original">{view.result.original}</p>
            <hr />
            <p className="tp-text">{view.result.text}</p>
          </div>
          <footer>
            <button className="btn small primary" onClick={() => onCopy(view.result.text)}>
              <Copy size={13} strokeWidth={2} />
              复制译文
            </button>
          </footer>
        </>
      )}
    </Glass>
  );
}
