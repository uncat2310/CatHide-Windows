import { Copy, Languages, TextSelect, X } from "lucide-react";
import type { Translated } from "../lib/translate";
import { Glass } from "./Glass";

/** `ocr`: 识别文字 only (no translation). */
export type TranslateView = (
  | { kind: "busy"; title: string }
  /** The translation so far, while it streams in. */
  | { kind: "partial"; original: string; text: string }
  | { kind: "done"; result: Translated }
  | { kind: "error"; message: string }
) & { ocr?: boolean };

interface Props {
  view: TranslateView;
  onCopy: (text: string) => void;
  onClose: () => void;
}

/** 翻译 result beside the image: the recognised text on top, the translation below it; or, for
 * 识别文字, just the text. */
export function TranslatePanel({ view, onCopy, onClose }: Props) {
  return (
    <Glass className="translate-panel" radius={18} frost={0.5} role="dialog" aria-label={view.ocr ? "识别文字" : "翻译"}>
      <header>
        {view.ocr ? <TextSelect size={15} strokeWidth={2} /> : <Languages size={15} strokeWidth={2} />}
        <span>
          {view.kind === "done"
            ? view.ocr
              ? "识别出的文字"
              : `翻译为${view.result.target}`
            : view.kind === "busy"
              ? view.title
              : view.kind === "partial"
                ? "正在翻译…"
                : view.ocr
                  ? "识别没有完成"
                  : "翻译没有完成"}
        </span>
        {view.kind === "done" && <small>{view.result.provider}</small>}
        <button className="icon-btn" onClick={onClose} aria-label="关闭" data-tip="关闭 (Esc)">
          <X size={14} strokeWidth={2} />
        </button>
      </header>
      {(view.kind === "busy" || view.kind === "partial") && <div className="tp-busy" aria-busy="true" />}
      {view.kind === "partial" && (
        <div className="tp-scroll soft-scroll">
          <p className="tp-original">{view.original}</p>
          <hr />
          <p className="tp-text">{view.text}</p>
        </div>
      )}
      {view.kind === "error" && <p className="tp-error">{view.message}</p>}
      {view.kind === "done" && (
        <>
          <div className="tp-scroll soft-scroll">
            {!view.ocr && (
              <>
                <p className="tp-original">{view.result.original}</p>
                <hr />
              </>
            )}
            <p className="tp-text">{view.result.text}</p>
          </div>
          <footer>
            <button className="btn small primary" onClick={() => onCopy(view.result.text)}>
              <Copy size={13} strokeWidth={2} />
              {view.ocr ? "复制文字" : "复制译文"}
            </button>
          </footer>
        </>
      )}
    </Glass>
  );
}
