import { TableResult } from "./TableResult";
import { Copy, Languages, TextSelect, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { codeOfTarget, type TargetLang } from "../lib/translate";
import { LangPicker } from "./LangPicker";
import type { Translated } from "../lib/translate";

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
    <div className="translate-panel acrylic" role="dialog" aria-label={view.ocr ? "识别文字" : "翻译"}>
      <header>
        {view.ocr ? <TextSelect size={15} strokeWidth={2} /> : <Languages size={15} strokeWidth={2} />}
        <span>
          {view.kind === "done"
            ? view.ocr
              ? view.result.table ? "识别结果" : "识别出的文字"
              : `翻译为${view.result.target}`
            : view.kind === "busy"
              ? view.title
              : view.kind === "partial"
                ? view.text
                  ? "正在翻译…"
                  : "正在识别文字…"
                : view.ocr
                  ? "识别没有完成"
                  : "翻译没有完成"}
        </span>
        {view.kind === "done" && <small title={view.result.provider}>{view.result.provider}</small>}
        <button className="icon-btn" onClick={onClose} aria-label="关闭" data-tip="关闭 (Esc)">
          <X size={14} strokeWidth={2} />
        </button>
      </header>
      {(view.kind === "busy" || view.kind === "partial") && <div className="tp-busy" aria-busy="true" />}
      {view.kind === "partial" && (
        <div className="tp-scroll soft-scroll">
          <p className="tp-original">{view.original}</p>
          {/* Read and translated in one request: the text shows while it is still being read. */}
          {view.text && (
            <>
              <hr />
              <p className="tp-text">{view.text}</p>
            </>
          )}
        </div>
      )}
      {view.kind === "error" && <p className="tp-error tp-scroll soft-scroll" role="alert">{view.message}</p>}
      {view.kind === "done" && view.ocr && (
        <TableResult table={view.result.table} review={view.result.review}>
          <EditableText key={view.result.text} text={view.result.text} onCopy={onCopy} />
        </TableResult>
      )}
      {view.kind === "done" && !view.ocr && (
        <>
          <div className="tp-scroll soft-scroll">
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
    </div>
  );
}

async function invoke<T>(cmd: string, args?: Record<string, unknown>) {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(cmd, args);
}

// A reopened panel must not accept the previous panel's streaming translation.
let nextTextJob = 1000;

/** 识别文字's result: the text to correct by hand, then copy or translate (translation below). */
function EditableText({ text, onCopy }: { text: string; onCopy: (text: string) => void }) {
  const [value, setValue] = useState(text);
  const [tr, setTr] = useState<{ busy: boolean; text: string; target?: string; error?: string; lang: TargetLang } | null>(null);
  const job = useRef(0);
  useEffect(() => {
    let gone = false;
    let off: (() => void) | undefined;
    void import("@tauri-apps/api/event").then(async ({ listen }) => {
      off = await listen<{ job: number; text: string }>("translate-text-partial", (e) => {
        if (e.payload.job === job.current) setTr((t) => (t?.busy ? { ...t, text: e.payload.text } : t));
      });
      if (gone) off();
    });
    return () => { gone = true; off?.(); };
  }, []);
  const translate = async (target?: TargetLang) => {
    const mine = ++nextTextJob;
    job.current = mine;
    setTr((t) => ({ busy: true, text: "", lang: target ?? t?.lang ?? "zh" }));
    try {
      const r = await invoke<{ text: string; target: string }>("translate_text", { text: value, job: mine, target: target ?? null });
      if (mine === job.current) setTr({ busy: false, text: r.text, target: r.target, lang: codeOfTarget(r.target) });
    } catch (e) {
      if (mine === job.current) setTr((t) => ({ busy: false, text: "", error: String(e), lang: t?.lang ?? "zh" }));
    }
  };
  return (
    <>
      <textarea className="tp-edit soft-scroll" value={value} onChange={(e) => {
        job.current = 0;
        setValue(e.target.value);
        setTr(null);
      }} spellCheck={false} aria-label="识别出的文字（可以修改）" />
      {tr?.busy && !tr.text && <div className="tp-busy" aria-busy="true" />}
      {tr?.text && <p className="tp-text tp-scroll soft-scroll">{tr.text}</p>}
      {tr?.error && <p className="tp-error tp-scroll soft-scroll" role="alert">{tr.error}</p>}
      <footer>
        {tr && (
          <LangPicker value={tr.lang} onPick={(t) => void translate(t)} />
        )}
        <button className="btn small" disabled={!value.trim() || tr?.busy} onClick={() => void translate()}>
          <Languages size={13} strokeWidth={2} />
          翻译
        </button>
        <button className="btn small primary" disabled={!value.trim()} onClick={() => onCopy(tr?.text && !tr.busy ? tr.text : value)}>
          <Copy size={13} strokeWidth={2} />
          {tr?.text && !tr.busy ? "复制译文" : "复制文字"}
        </button>
      </footer>
    </>
  );
}
