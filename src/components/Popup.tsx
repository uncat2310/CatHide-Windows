import type { CellReview } from "../lib/translate";
import { TableResult } from "./TableResult";
import { Copy, Languages, Pin, PinOff, TextSelect, X } from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { codeOfTarget, type TargetLang } from "../lib/translate";
import { LangPicker } from "./LangPicker";

/**
 * 划词翻译: the small window beside the mouse pointer. The selected text on top (editable: change it
 * and press Ctrl+Enter), the translation streaming in below. Esc, ✕ or clicking elsewhere hides
 * it, unless pinned.
 */

async function invoke<T>(cmd: string, args?: Record<string, unknown>) {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(cmd, args);
}

interface Result {
  text: string;
  target: string;
  provider: string;
}

type View = { kind: "idle" } | { kind: "busy"; text: string } | { kind: "done"; result: Result } | { kind: "error"; message: string };

/** What Rust asks the popup to show: 划词翻译, or 识别文字 from a screenshot. */
interface Show {
  mode: "translate" | "ocr";
  text: string;
  busy: boolean;
  /** Who read it (识别文字), or why it failed. */
  provider: string;
  /** What QR codes in the picture say. */
  codes: string[];
  table?: string[][] | null;
  review?: CellReview[];
}

export function Popup() {
  const [original, setOriginal] = useState("");
  const [view, setView] = useState<View>({ kind: "idle" });
  const [pinned, setPinned] = useState(false);
  const [copied, setCopied] = useState(false);
  /** The language asked for last (shown on the picker while it translates, or if it failed). */
  const [lang, setLang] = useState<TargetLang>("zh");
  /** 识别文字: reading, then the text to look over and edit; translating it switches to "translate". */
  const [ocr, setOcr] = useState<Show | null>(null);
  const job = useRef(0);
  const copiedTimer = useRef<number | undefined>(undefined);
  useEffect(() => () => window.clearTimeout(copiedTimer.current), []);
  const box = useRef<HTMLDivElement>(null);
  const pinnedRef = useRef(pinned);
  pinnedRef.current = pinned;

  const translate = useCallback(async (text: string, target?: TargetLang) => {
    const t = text.trim();
    const mine = ++job.current;
    setCopied(false);
    if (target) setLang(target);
    if (!t) return setView({ kind: "error", message: "没有取到选中的文字。先选中文字再按快捷键；有的程序不让读取选中内容，可以复制后粘贴到上面。" });
    setView({ kind: "busy", text: "" });
    try {
      const r = await invoke<Result>("translate_text", { text: t, job: mine, target: target ?? null });
      if (mine === job.current) {
        setView({ kind: "done", result: r });
        setLang(codeOfTarget(r.target));
      }
    } catch (e) {
      if (mine === job.current) setView({ kind: "error", message: String(e) });
    }
  }, []);

  // The text arrives with each hotkey press; on first load, ask for it.
  useEffect(() => {
    const off: (() => void)[] = [];
    // Unmounted before a listener was in place: it stops at once instead of staying behind.
    let gone = false;
    const keep = (...fs: (() => void)[]) => fs.forEach((f) => (gone ? f() : off.push(f)));
    void (async () => {
      const { listen } = await import("@tauri-apps/api/event");
      let received = false;
      const take = (m: Show) => {
        if (gone) return;
        received = true;
        setCopied(false);
        // A button clicked last time keeps no focus ring into this showing.
        (document.activeElement as HTMLElement | null)?.blur?.();
        if (m.mode === "ocr") {
          job.current++;
          setOcr(m);
          setOriginal(m.text);
          setView({ kind: "idle" });
          if (!m.busy) setPinned(true);
        } else {
          setOcr(null);
          setOriginal(m.text);
          setPinned(false);
          void translate(m.text);
        }
      };
      keep(
        await listen<Show>("popup-show", (e) => take(e.payload)),
        await listen<{ job: number; text: string }>("translate-text-partial", (e) => {
          if (e.payload.job === job.current) setView((v) => (v.kind === "busy" ? { kind: "busy", text: e.payload.text } : v));
        }),
      );
      const first = await invoke<Show | null>("popup_text");
      if (first && !received) take(first);
    })();
    return () => {
      gone = true;
      off.forEach((f) => f());
    };
  }, [translate]);

  // Hidden when it loses focus (unless pinned), and on Esc.
  useEffect(() => {
    const blur = () => !pinnedRef.current && void invoke("popup_hide");
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape") void invoke("popup_hide");
    };
    window.addEventListener("blur", blur);
    window.addEventListener("keydown", key);
    return () => {
      window.removeEventListener("blur", blur);
      window.removeEventListener("keydown", key);
    };
  }, []);

  // The window is as tall as what it shows.
  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    let lastHeight = 0;
    const fit = () => {
      const height = Math.max(120, Math.min(560, Math.ceil(el.getBoundingClientRect().height)));
      if (height === lastHeight) return;
      lastHeight = height;
      void invoke("popup_resize", { height, columns: ocr?.table?.[0]?.length ?? 0 });
    };
    const ro = new ResizeObserver(fit);
    ro.observe(el);
    return () => ro.disconnect();
  }, [ocr?.table]);

  // The source stays fixed while a translation streams in.
  const rows = useMemo(() => {
    const max = ocr ? 12 : 4;
    return Math.min(max, Math.max(ocr ? 3 : 1, Math.ceil(original.length / 34), original.split("\n", max).length));
  }, [original, ocr]);
  const shown = view.kind === "done" ? view.result.text : view.kind === "busy" ? view.text : "";
  const copy = (text: string) =>
    void navigator.clipboard.writeText(text).then(() => {
      window.clearTimeout(copiedTimer.current);
      setCopied(true);
      copiedTimer.current = window.setTimeout(() => setCopied(false), 1200);
    });

  return (
    <div className="popup" ref={box}>
      <header data-tauri-drag-region>
        {ocr ? <TextSelect size={16} /> : <Languages size={16} />}
        <span data-tauri-drag-region>{ocr ? (ocr.busy ? "正在识别…" : ocr.table ? "识别结果" : "识别出的文字") : view.kind === "done" ? `翻译 → ${view.result.target}` : "翻译"}</span>
        {(ocr ? !ocr.busy && ocr.provider : view.kind === "done") && <small title={ocr?.provider} data-tauri-drag-region>{ocr ? ocr.provider : view.kind === "done" ? view.result.provider : ""}</small>}
        <button className="icon-btn" onClick={() => setPinned(!pinned)} aria-pressed={pinned} aria-label={pinned ? "取消固定" : "固定"} data-tip={pinned ? "取消固定" : "固定（点别处不关闭）"}>
          {pinned ? <PinOff size={13} strokeWidth={2} /> : <Pin size={13} strokeWidth={2} />}
        </button>
        <button className="icon-btn" onClick={() => void invoke("popup_hide")} aria-label="关闭" data-tip="关闭 (Esc)">
          <X size={14} strokeWidth={2} />
        </button>
      </header>
      <TableResult table={ocr?.table} review={ocr?.review}>
        <textarea
          className="popup-original soft-scroll"
          aria-label={ocr ? "识别出的文字" : "翻译原文"}
          value={original}
          rows={rows}
          onChange={(e) => { setOriginal(e.target.value); setCopied(false); }}
          onKeyDown={(e) => {
            if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
              e.preventDefault();
              setOcr(null);
              void translate(original);
            }
          }}
          placeholder={ocr ? (ocr.busy ? "" : "没有识别到文字") : "选中的文字（可以修改，Ctrl+Enter 重新翻译）"}
          spellCheck={false}
        />
        {((view.kind === "busy" && !view.text) || ocr?.busy) && <div className="tp-busy" aria-busy="true" />}
        {ocr && ocr.codes.length > 0 && (
          <div className="popup-codes soft-scroll">
            {ocr.codes.map((c) => (
              <div key={c} className="popup-code">
                <span title={c}>二维码：{c}</span>
                {/^https?:\/\//i.test(c) ? (
                  <button className="btn small" onClick={() => void invoke("open_link", { url: c })}>
                    打开链接
                  </button>
                ) : (
                  <button className="btn small" onClick={() => void navigator.clipboard.writeText(c)}>
                    复制
                  </button>
                )}
              </div>
            ))}
          </div>
        )}
        {ocr && !ocr.busy && (
          <footer>
            <button className="btn small" disabled={!original.trim()} onClick={() => (setOcr(null), void translate(original))}>
              <Languages size={13} strokeWidth={2} />
              翻译
            </button>
            <button className="btn small primary" disabled={!original.trim()} onClick={() => copy(original)}>
              <Copy size={13} strokeWidth={2} />
              {copied ? "已复制" : "复制文字"}
            </button>
          </footer>
        )}
      </TableResult>
      {shown && <p className="popup-text soft-scroll">{shown}</p>}
      {view.kind === "error" && <p className="popup-error soft-scroll" role="alert">{view.message}</p>}
      {!ocr && view.kind !== "idle" && (
        <footer>
          <LangPicker value={lang} onPick={(t) => void translate(original, t)} />
          {view.kind === "done" && <button className="btn small primary" onClick={() => copy(shown)}>
            <Copy size={13} strokeWidth={2} />
            {copied ? "已复制" : "复制译文"}
          </button>}
        </footer>
      )}
    </div>
  );
}
