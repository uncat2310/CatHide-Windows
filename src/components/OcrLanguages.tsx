import { Check } from "lucide-react";
import { useEffect, useState } from "react";
import { inTauri } from "../lib/platform";
import { Help } from "./Help";

const LANGS = [
  { code: "ko", name: "韩文" },
  { code: "ja", name: "日文" },
] as const;

async function invoke<T>(cmd: string, args?: Record<string, unknown>) {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(cmd, args);
}

/** Windows' own OCR packs for Korean and Japanese: without them that text can't be read. */
export function OcrLanguages() {
  const [have, setHave] = useState<string[] | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  useEffect(() => {
    if (inTauri) void invoke<string[]>("ocr_languages").then(setHave, () => setHave([]));
  }, []);
  if (!inTauri || !have) return null;
  const installed = (code: string) => have.some((t) => t.toLowerCase().startsWith(code));
  const install = async (code: string, name: string) => {
    setBusy(code);
    setNote(null);
    try {
      const now = await invoke<string[]>("install_ocr_language", { lang: code });
      setHave(now);
      setNote(now.some((t) => t.toLowerCase().startsWith(code)) ? `${name}识别已装好` : `${name}识别已装好，重新打开猫猫藏藏后生效`);
    } catch (e) {
      setNote(String(e) === "已取消" ? null : String(e));
    } finally {
      setBusy(null);
    }
  };
  return (
    <div className="switch-row stacked">
      <div className="switch-line">
        <span>
          识别韩文、日文
          <Help>Windows 自带的文字识别按语言安装，没装的语言认不出来。点一下从 Windows 更新安装（每种几 MB），Windows 会请你确认管理员权限。</Help>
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
                {busy === code ? "正在安装…" : `安装${name}`}
              </button>
            ),
          )}
        </span>
      </div>
      {note && <small className={note.includes("装好") ? "" : "warn"}>{note}</small>}
    </div>
  );
}
