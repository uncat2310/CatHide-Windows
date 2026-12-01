import { Copy, Languages, Pin, PinOff, X } from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { codeOfTarget, TARGET_CHIPS, type TargetLang } from "../lib/translate";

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

export function Popup() {
  const [original, setOriginal] = useState("");
  const [view, setView] = useState<View>({ kind: "idle" });
  const [pinned, setPinned] = useState(false);
  const [copied, setCopied] = useState(false);
  const job = useRef(0);
  const box = useRef<HTMLDivElement>(null);
  const pinnedRef = useRef(pinned);
  pinnedRef.current = pinned;

  const translate = useCallback(async (text: string, target?: TargetLang) => {
    const t = text.trim();
    const mine = ++job.current;
    setCopied(false);
    if (!t) return setView({ kind: "error", message: "没有取到选中的文字。先选中文字再按快捷键；有的程序不让读取选中内容，可以复制后粘贴到上面。" });
    setView({ kind: "busy", text: "" });
    try {
      const r = await invoke<Result>("translate_text", { text: t, job: mine, target: target ?? null });
      if (mine === job.current) setView({ kind: "done", result: r });
    } catch (e) {
      if (mine === job.current) setView({ kind: "error", message: String(e) });
    }
  }, []);

  // The text arrives with each hotkey press; on first load, ask for it.
  useEffect(() => {
    let off: (() => void)[] = [];
    void (async () => {
      const { listen } = await import("@tauri-apps/api/event");
      off.push(
        await listen<string>("popup-text", (e) => {
          setOriginal(e.payload);
          setPinned(false);
          void translate(e.payload);
        }),
        await listen<{ job: number; text: string }>("translate-text-partial", (e) => {
          if (e.payload.job === job.current) setView((v) => (v.kind === "busy" ? { kind: "busy", text: e.payload.text } : v));
        }),
      );
      const first = await invoke<string | null>("popup_text");
      if (first !== null) {
        setOriginal(first);
        void translate(first);
      }
    })();
    return () => off.forEach((f) => f());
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
    const fit = () => void invoke("popup_resize", { height: Math.ceil(el.getBoundingClientRect().height) });
    fit();
    const ro = new ResizeObserver(fit);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const shown = view.kind === "done" ? view.result.text : view.kind === "busy" ? view.text : "";
  const copy = () =>
    void navigator.clipboard.writeText(shown).then(() => {
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1200);
    });

  return (
    <div className="popup" ref={box}>
      <header data-tauri-drag-region>
        <Languages size={14} strokeWidth={2} />
        <span data-tauri-drag-region>{view.kind === "done" ? `划词翻译 → ${view.result.target}` : "划词翻译"}</span>
        {view.kind === "done" && <small data-tauri-drag-region>{view.result.provider}</small>}
        <button className="icon-btn" onClick={() => setPinned(!pinned)} aria-pressed={pinned} aria-label={pinned ? "取消固定" : "固定"} data-tip={pinned ? "取消固定" : "固定（点别处不关闭）"}>
          {pinned ? <PinOff size={13} strokeWidth={2} /> : <Pin size={13} strokeWidth={2} />}
        </button>
        <button className="icon-btn" onClick={() => void invoke("popup_hide")} aria-label="关闭" data-tip="关闭 (Esc)">
          <X size={14} strokeWidth={2} />
        </button>
      </header>
      <textarea
        className="popup-original soft-scroll"
        value={original}
        rows={Math.min(4, Math.max(1, original.split("\n").length, Math.ceil(original.length / 34)))}
        onChange={(e) => setOriginal(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
            e.preventDefault();
            void translate(original);
          }
        }}
        placeholder="选中的文字（可以修改，Ctrl+Enter 重新翻译）"
        spellCheck={false}
      />
      {view.kind === "busy" && !view.text && <div className="tp-busy" aria-busy="true" />}
      {shown && <p className="popup-text soft-scroll">{shown}</p>}
      {view.kind === "error" && <p className="popup-error">{view.message}</p>}
      {(view.kind === "done" || view.kind === "error") && (
        <footer>
          <span className="tr-seg lang-chips" role="radiogroup" aria-label="译成">
            {TARGET_CHIPS.map((c) => {
              const on = view.kind === "done" && codeOfTarget(view.result.target) === c.id;
              return (
                <button key={c.id} role="radio" aria-checked={on} className={on ? "on" : ""} onClick={() => void translate(original, c.id)}>
                  {c.label}
                </button>
              );
            })}
          </span>
          {view.kind === "done" && <button className="btn small primary" onClick={copy}>
            <Copy size={13} strokeWidth={2} />
            {copied ? "已复制" : "复制译文"}
          </button>}
        </footer>
      )}
    </div>
  );
}
