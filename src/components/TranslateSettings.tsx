import { useEffect, useState } from "react";
import { PRESETS, useTranslateConfig, type TranslateConfig } from "../lib/translate";
import { Combo } from "./Combo";
import { Help } from "./Help";


type Draft = Omit<TranslateConfig, "hasKey" | "aiOcr">;

/** Settings → 翻译: target language, bilibili's free Index-Translate or any OpenAI-compatible service. */
export function TranslateSettings() {
  const t = useTranslateConfig();
  const [draft, setDraft] = useState<Draft | null>(null);
  const [key, setKey] = useState("");
  const [dirty, setDirty] = useState(false);
  const [models, setModels] = useState<string[]>([]);
  const [loadingModels, setLoadingModels] = useState(false);
  /** Why the model list could not be read (shown in the open list). */
  const [modelsError, setModelsError] = useState<string | null>(null);
  /** 「已保存」 on 保存, for a moment. */
  const [flash, setFlash] = useState(false);
  useEffect(() => {
    if (!flash) return;
    const id = setTimeout(() => setFlash(false), 1800);
    return () => clearTimeout(id);
  }, [flash]);
  /** 删除 asks once more on the button itself before the key goes. */
  const [confirmDelete, setConfirmDelete] = useState(false);
  useEffect(() => {
    if (!confirmDelete) return;
    const id = setTimeout(() => setConfirmDelete(false), 3000);
    return () => clearTimeout(id);
  }, [confirmDelete]);
  // The saved service's models, read as soon as the settings open (and again after its address
  // or key changed), so both model lists can be opened straight away.
  const savedUrl = t.cfg?.provider === "custom" ? t.cfg.baseUrl.trim() : "";
  const { models: listModels } = t;
  useEffect(() => {
    if (!savedUrl) return;
    let gone = false;
    setLoadingModels(true);
    setModelsError(null);
    listModels(savedUrl)
      .then(
        (list) => !gone && setModels(list),
        (e) => !gone && (setModels([]), setModelsError(String(e))),
      )
      .finally(() => !gone && setLoadingModels(false));
    return () => {
      gone = true;
    };
  }, [savedUrl, t.cfg?.hasKey, listModels]);
  useEffect(() => {
    if (t.cfg && !dirty) setDraft({ provider: t.cfg.provider, baseUrl: t.cfg.baseUrl, model: t.cfg.model, target: t.cfg.target, thinking: t.cfg.thinking });
  }, [t.cfg, dirty]);
  if (!t.cfg || !draft) return null;
  const saved = t.cfg;
  const customReady = !!draft.baseUrl.trim() && !!draft.model.trim();
  const changed = dirty;
  const modelsHint = loadingModels
    ? "正在读取服务商的模型列表…"
    : modelsError
      ? `读取模型列表失败：${modelsError.split("：")[0]}。也可以直接输入模型名`
      : !draft.baseUrl.trim()
        ? "先填好接口地址"
        : "这个服务没有列出模型，可以直接输入模型名";

  const savedDraft: Draft = { provider: saved.provider, baseUrl: saved.baseUrl, model: saved.model, target: saved.target, thinking: saved.thinking };
  /** Changes that take effect at once (language, thinking, which service): only that field changes
   * in the saved settings; an address being edited stays a draft until 保存. */
  const apply = (patch: Partial<Draft>) => {
    setDraft({ ...draft, ...patch });
    void t.save({ ...savedDraft, ...patch });
  };
  const edit = (patch: Partial<Draft>) => {
    setDraft({ ...draft, ...patch });
    setDirty(true);
    setFlash(false);
    t.setNote(null);
  };
  const saveCustom = async () => {
    if (!customReady) return false;
    const ok = await t.save({ ...draft, provider: "custom" }, key ? key : undefined);
    if (ok) {
      t.setNote({ ok: true, text: key ? "已保存，API Key 已存入系统凭据。" : "已保存。" });
      setFlash(true);
      setKey("");
      setDirty(false);
    }
    return ok;
  };
  const deleteKey = async () => {
    if (!confirmDelete) return setConfirmDelete(true);
    setConfirmDelete(false);
    if (await t.save(savedDraft, "")) t.setNote({ ok: true, text: "已删除 API Key。" });
  };
  const pickProvider = (p: "bilibili" | "custom") => {
    if (p === "bilibili") {
      setDirty(false);
      apply({ provider: "bilibili" });
    } else if (saved.baseUrl && saved.model) apply({ provider: "custom" });
    else edit({ provider: "custom" });
  };
  /** A model list opened while empty: read it now (an address not saved yet, or a retry). */
  const loadModels = async () => {
    if (models.length || loadingModels || !draft.baseUrl.trim()) return;
    setLoadingModels(true);
    setModelsError(null);
    try {
      // A key typed but not saved yet is saved first, so the list request can use it.
      if (key) await t.save(savedDraft, key).then((ok) => ok && setKey(""));
      setModels(await t.models(draft.baseUrl));
    } catch (e) {
      setModelsError(String(e));
    } finally {
      setLoadingModels(false);
    }
  };
  const test = async () => {
    if (draft.provider === "custom" && (changed || key)) {
      if (!(await saveCustom())) return;
    }
    await t.test();
  };

  return (
    <section className="settings-sec">
      <h3>翻译</h3>
      <div className="switch-row stacked">
        <span>
          翻译服务
          <Help>默认译成中文（中文原文译成英文），在翻译结果上可以换成英、日、韩。文字在本机识别，只把识别出的文字发给翻译服务，不发送图片；已打码的地方不会被识别。</Help>
        </span>
        <div className="tr-choice" role="radiogroup" aria-label="翻译服务">
          <label className={draft.provider === "bilibili" ? "on" : ""}>
            <input type="radio" name="tr-provider" checked={draft.provider === "bilibili"} onChange={() => pickProvider("bilibili")} />
            <b>哔哩哔哩 Index-Translate</b>
            <small>免费，无需 API Key</small>
          </label>
          <label className={draft.provider === "custom" ? "on" : ""}>
            <input type="radio" name="tr-provider" checked={draft.provider === "custom"} onChange={() => pickProvider("custom")} />
            <b>自定义 OpenAI 兼容接口</b>
            <small>DeepSeek、通义千问、Kimi、OpenAI、本机 Ollama 等</small>
          </label>
        </div>
        {draft.provider === "custom" && (
          <div className="tr-fields">
            <div className="tr-row">
              <span>服务商</span>
              <Combo
                ariaLabel="服务商"
                value={PRESETS.find((p) => p.url === draft.baseUrl)?.name ?? ""}
                options={PRESETS.map((p) => p.name)}
                emptyLabel="其他（手动填写地址）"
                onChange={(name) => {
                  const p = PRESETS.find((x) => x.name === name);
                  if (p) {
                    setModels([]);
                    edit({ baseUrl: p.url, model: p.model ?? "" });
                  }
                }}
              />
            </div>
            <label>
              <span>接口地址</span>
              <input type="text" spellCheck={false} value={draft.baseUrl} onChange={(e) => edit({ baseUrl: e.target.value })} placeholder="https://api.deepseek.com" />
            </label>
            <div className="tr-row">
              <span>API Key</span>
              <span className="tr-model">
                <input
                  type="password"
                  aria-label="API Key"
                  spellCheck={false}
                  autoComplete="off"
                  value={key}
                  onChange={(e) => {
                    setKey(e.target.value);
                    setDirty(true);
                    setFlash(false);
                  }}
                  placeholder={saved.hasKey ? "已存入系统凭据，留空则不变" : "存入系统凭据；本机服务可留空"}
                />
                {saved.hasKey && (
                  <button className={confirmDelete ? "btn small danger" : "btn small"} onClick={() => void deleteKey()}>
                    {confirmDelete ? "确认删除" : "删除"}
                  </button>
                )}
              </span>
            </div>
            <div className="tr-row">
              <span>模型</span>
              <span className="tr-model">
                <Combo editable ariaLabel="模型" value={draft.model} options={models} onChange={(m) => edit({ model: m })} placeholder="点开选择，或直接输入模型名" emptyHint={modelsHint} onOpen={() => void loadModels()} />
              </span>
            </div>
            <label className="tr-switch">
              <span>
                思考模式
                <Help>让支持思考的模型（DeepSeek、通义千问、GLM、豆包等）先推理再翻译，更准但慢很多，一般建议关闭。</Help>
              </span>
              <input type="checkbox" role="switch" checked={draft.thinking} onChange={(e) => apply({ thinking: e.target.checked })} />
            </label>
            <label className="tr-switch">
              <span>
                AI 识图
                <Help>开启：截图直接发给 AI，由它识图并翻译，更准也更快。关闭：在本机识别文字，只把文字发给 AI。</Help>
              </span>
              <input type="checkbox" role="switch" checked={!!saved.aiOcr} onChange={(e) => void t.setAiOcr(e.target.checked)} />
            </label>
            {saved.aiOcr && <small className="warn">截图会上传到 {draft.baseUrl || "你填的接口"}。</small>}
          </div>
        )}
        <div className="tr-actions">
          <small className={t.note ? (t.note.ok ? "ok" : "warn") : ""}>{t.note ? t.note.text : changed ? "有未保存的修改" : ""}</small>
          <span className="snip-key">
            <button className="btn small" disabled={t.testing || (draft.provider === "custom" && !customReady)} onClick={() => void test()} data-tip={changed ? "先保存，再试着翻译一句" : "试着翻译一句，检查能否连上"}>
              {t.testing ? "测试中…" : "测试"}
            </button>
            {draft.provider === "custom" && (
              <button className="btn small primary" disabled={!changed || !customReady} onClick={() => void saveCustom()}>
                {flash ? "已保存 ✓" : "保存"}
              </button>
            )}
          </span>
        </div>
      </div>
    </section>
  );
}
