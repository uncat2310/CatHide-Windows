import { Check } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { inTauri } from "../lib/platform";
import { Help } from "./Help";

const LANGS = [
  { code: "ko", name: "韩文" },
  { code: "ja", name: "日文" },
] as const;

interface State {
  have: string[];
  /** The pack Windows is installing now (also after settings were closed and opened again). */
  installing: { lang: string; secs: number } | null;
}

async function invoke<T>(cmd: string, args?: Record<string, unknown>) {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(cmd, args);
}

const clock = (s: number) => `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;

/** Windows' own OCR packs for Korean and Japanese: without them that text can't be read. */
export function OcrLanguages() {
  const [state, setState] = useState<State | null>(null);
  const [note, setNote] = useState<{ ok: boolean; text: string } | null>(null);
  const refresh = useCallback(() => invoke<State>("ocr_languages").then(setState, () => undefined), []);
  useEffect(() => {
    if (inTauri) void refresh();
  }, [refresh]);
  // While Windows installs one, show for how long (it usually takes a few minutes).
  const busy = state?.installing;
  useEffect(() => {
    if (!busy) return;
    const t = window.setInterval(() => void refresh(), 1000);
    return () => clearInterval(t);
  }, [busy, refresh]);
  if (!inTauri || !state) return null;
  const installed = (code: string) => state.have.some((t) => t.toLowerCase().startsWith(code));
  const install = async (code: string, name: string) => {
    setNote(null);
    setState((s) => s && { ...s, installing: { lang: code, secs: 0 } });
    try {
      await invoke("install_ocr_language", { lang: code });
      const now = await invoke<State>("ocr_languages");
      setState(now);
      const ok = now.have.some((t) => t.toLowerCase().startsWith(code));
      setNote({ ok: true, text: ok ? `${name}识别已装好` : `${name}识别已装好，重新打开猫猫藏藏后生效` });
    } catch (e) {
      if (String(e) !== "已取消") setNote({ ok: false, text: String(e) });
      void refresh();
    }
  };
  return (
    <div className="switch-row stacked">
      <div className="switch-line">
        <span>
          识别韩文、日文
          <Help>
            Windows 自带的文字识别按语言安装，没装的语言认不出来。点一下从 Windows 更新安装（每种几 MB），Windows 会请你确认管理员权限；安装由 Windows 在后台完成，通常要几分钟，期间可以照常使用。
          </Help>
        </span>
        <span className="ocr-langs">
          {LANGS.map(({ code, name }) =>
            installed(code) ? (
              <span key={code} className="ocr-lang-ok">
                <Check size={12} strokeWidth={2.5} />
                {name}
              </span>
            ) : (
              <button key={code} className="btn small" disabled={!!busy} onClick={() => void install(code, name)}>
                {busy?.lang === code ? `正在安装 ${clock(busy.secs)}` : `安装${name}`}
              </button>
            ),
          )}
        </span>
      </div>
      {busy && <small>Windows 正在后台下载并安装，通常要几分钟，可以关掉设置继续用。</small>}
      {note && <small className={note.ok ? "" : "warn"}>{note.text}</small>}
    </div>
  );
}
