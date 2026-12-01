import { useEffect, useRef, useState } from "react";
import { Glass } from "./Glass";

/** Asks for a PDF's password. The password goes only to Windows' PDF reader on this computer. */
export function PasswordDialog(p: { name: string; error?: string; onSubmit: (password: string) => void; onCancel: () => void }) {
  const [pw, setPw] = useState("");
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => {
    input.current?.focus();
    input.current?.select();
  }, [p.error]);
  return (
    <div className="scrim" onPointerDown={(e) => e.target === e.currentTarget && p.onCancel()}>
      <Glass className="dialog" radius={18} frost={0.65} role="dialog" aria-labelledby="pw-title">
        <h2 id="pw-title">“{p.name}”需要密码</h2>
        <p>这个 PDF 设置了打开密码。密码只用于在本机打开文件，不会被保存。</p>
        <form
          className="pw-form"
          onSubmit={(e) => {
            e.preventDefault();
            if (pw) p.onSubmit(pw);
          }}
        >
          <input
            ref={input}
            type="password"
            value={pw}
            onChange={(e) => setPw(e.target.value)}
            onKeyDown={(e) => e.key === "Escape" && p.onCancel()}
            placeholder="输入密码"
            aria-label="PDF 密码"
            aria-invalid={!!p.error}
            autoComplete="off"
          />
          {p.error && <span className="pw-error">{p.error}</span>}
          <div className="dialog-buttons">
            <button type="submit" className="btn primary" disabled={!pw}>
              打开
            </button>
            <button type="button" className="btn" onClick={p.onCancel}>
              跳过这个文件
            </button>
          </div>
        </form>
      </Glass>
    </div>
  );
}
