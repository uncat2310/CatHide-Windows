import { useEffect, useState } from "react";
import { useTranslateConfig } from "../lib/translate";

/** Settings → 翻译: bilibili's free Index-Translate, or any OpenAI-compatible service. */
export function TranslateSettings() {
  const t = useTranslateConfig();
  const [provider, setProvider] = useState<"bilibili" | "custom">("bilibili");
  const [baseUrl, setBaseUrl] = useState("");
  const [model, setModel] = useState("");
  const [key, setKey] = useState("");
  const [dirty, setDirty] = useState(false);
  useEffect(() => {
    if (!t.cfg) return;
    setProvider(t.cfg.provider);
    setBaseUrl(t.cfg.baseUrl);
    setModel(t.cfg.model);
  }, [t.cfg]);
  if (!t.cfg) return null;

  const pick = (p: "bilibili" | "custom") => {
    setProvider(p);
    // 哔哩哔哩 needs nothing filled in: apply at once.
    if (p === "bilibili") void t.save({ provider: p, baseUrl, model });
    else setDirty(true);
  };
  const saveCustom = async () => {
    if (await t.save({ provider: "custom", baseUrl, model }, key ? key : undefined)) {
      setKey("");
      setDirty(false);
    }
  };
  const edit = (f: (v: string) => void) => (e: React.ChangeEvent<HTMLInputElement>) => {
    f(e.target.value);
    setDirty(true);
  };

  return (
    <section className="settings-sec">
      <h3>翻译</h3>
      <div className="switch-row stacked">
        <span>
          翻译服务
          <small>截图时框选后按 T 或点工具栏「翻译」；主窗口按 T 翻译当前图片或 PDF 页面（只识别不翻译按 O，不联网）。文字由 Windows 在本机识别，只把识别出的文字发给翻译服务，不发送图片；已打码的地方不会被识别。</small>
        </span>
        <div className="tr-choice" role="radiogroup" aria-label="翻译服务">
          <label className={provider === "bilibili" ? "on" : ""}>
            <input type="radio" name="tr-provider" checked={provider === "bilibili"} onChange={() => pick("bilibili")} />
            <b>哔哩哔哩 Index-Translate</b>
            <small>免费，不用 API Key，开箱即用。由 B 站提供的公开接口，可能限流或调整。</small>
          </label>
          <label className={provider === "custom" ? "on" : ""}>
            <input type="radio" name="tr-provider" checked={provider === "custom"} onChange={() => pick("custom")} />
            <b>自定义 OpenAI 兼容接口</b>
            <small>DeepSeek、通义千问、Kimi、OpenAI，或本机的 Ollama / LM Studio。</small>
          </label>
        </div>
        {provider === "custom" && (
          <div className="tr-fields">
            <label>
              <span>接口地址</span>
              <input type="text" spellCheck={false} value={baseUrl} onChange={edit(setBaseUrl)} placeholder="https://api.deepseek.com/v1" />
            </label>
            <label>
              <span>模型</span>
              <input type="text" spellCheck={false} value={model} onChange={edit(setModel)} placeholder="deepseek-chat" />
            </label>
            <label>
              <span>API Key</span>
              <input type="password" spellCheck={false} autoComplete="off" value={key} onChange={edit(setKey)} placeholder={t.cfg.hasKey ? "已保存（留空则不变）" : "本机服务可留空"} />
            </label>
            <div className="addon">
              <small>{t.cfg.hasKey ? "API Key 保存在 Windows 凭据管理器里，不写入文件。" : "API Key 会保存在 Windows 凭据管理器里，不写入文件。"}</small>
              <span className="snip-key">
                {t.cfg.hasKey && (
                  <button className="btn small" onClick={() => void t.save({ provider: "custom", baseUrl, model }, "")}>
                    删除 Key
                  </button>
                )}
                <button className="btn small primary" disabled={!dirty || !baseUrl.trim() || !model.trim()} onClick={() => void saveCustom()}>
                  保存
                </button>
              </span>
            </div>
          </div>
        )}
        <div className="addon">
          <small className={t.note ? (t.note.ok ? "ok" : "warn") : ""}>{t.note ? t.note.text : "可以先测试一下能不能连上。"}</small>
          <button className="btn small" disabled={t.testing || (provider === "custom" && dirty)} onClick={() => void t.test()}>
            {t.testing ? "测试中…" : "测试"}
          </button>
        </div>
      </div>
    </section>
  );
}
