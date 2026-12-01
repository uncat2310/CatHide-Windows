import { useEffect, useState } from "react";
import { PRESETS, useTranslateConfig, type TargetLang, type TranslateConfig } from "../lib/translate";
import { Combo } from "./Combo";
import { Help } from "./Help";

const TARGETS: { id: TargetLang; label: string }[] = [
  { id: "zh", label: "中文" },
  { id: "en", label: "英文" },
  { id: "ja", label: "日文" },
  { id: "ko", label: "韩文" },
];

type Draft = Omit<TranslateConfig, "hasKey" | "aiOcr" | "visionModel">;

/** Settings → 翻译: target language, bilibili's free Index-Translate or any OpenAI-compatible service. */
export function TranslateSettings() {
  const t = useTranslateConfig();
  const [draft, setDraft] = useState<Draft | null>(null);
  const [key, setKey] = useState("");
  const [dirty, setDirty] = useState(false);
  const [models, setModels] = useState<string[]>([]);
  const [loadingModels, setLoadingModels] = useState(false);
  const [openModels, setOpenModels] = useState(0);
  const [visionModel, setVisionModel] = useState("");
  useEffect(() => setVisionModel(t.cfg?.visionModel ?? ""), [t.cfg?.visionModel]);
  useEffect(() => {
    if (t.cfg && !dirty) setDraft({ provider: t.cfg.provider, baseUrl: t.cfg.baseUrl, model: t.cfg.model, target: t.cfg.target, thinking: t.cfg.thinking });
  }, [t.cfg, dirty]);
  if (!t.cfg || !draft) return null;
  const saved = t.cfg;
  const customReady = !!draft.baseUrl.trim() && !!draft.model.trim();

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
    t.setNote(null);
  };
  const saveCustom = async () => {
    if (!customReady) return false;
    const ok = await t.save({ ...draft, provider: "custom" }, key ? key : undefined);
    if (ok) {
      setKey("");
      setDirty(false);
    }
    return ok;
  };
  const pickProvider = (p: "bilibili" | "custom") => {
    if (p === "bilibili") {
      setDirty(false);
      apply({ provider: "bilibili" });
    } else if (saved.baseUrl && saved.model) apply({ provider: "custom" });
    else edit({ provider: "custom" });
  };
  const fetchModels = async () => {
    setLoadingModels(true);
    t.setNote(null);
    try {
      // A key typed but not saved yet is saved first, so the list request can use it.
      if (key) await t.save(savedDraft, key).then((ok) => ok && setKey(""));
      const list = await t.models(draft.baseUrl);
      setModels(list);
      setOpenModels((n) => n + 1);
      t.setNote({ ok: true, text: `找到 ${list.length} 个模型。` });
    } catch (e) {
      t.setNote({ ok: false, text: String(e) });
    } finally {
      setLoadingModels(false);
    }
  };
  const test = async () => {
    if (draft.provider === "custom" && (dirty || key)) {
      if (!(await saveCustom())) return;
    }
    await t.test();
  };

  return (
    <section className="settings-sec">
      <h3>翻译</h3>
      <div className="switch-row stacked">
        <div className="switch-line">
          <span>
            翻译成
            <Help>原文已经是这种语言时，改为译成英文（选英文时改为中文）。</Help>
          </span>
          <span className="tr-seg" role="radiogroup" aria-label="翻译成">
            {TARGETS.map((x) => (
              <button key={x.id} role="radio" aria-checked={draft.target === x.id} className={draft.target === x.id ? "on" : ""} onClick={() => apply({ target: x.id })}>
                {x.label}
              </button>
            ))}
          </span>
        </div>
      </div>
      <div className="switch-row stacked">
        <span>
          翻译服务
          <Help>截图后按 T 翻译、按 O 只识别文字（不联网）；主窗口里同样可以。文字在本机识别，只把识别出的文字发给翻译服务，不发送图片；已打码的地方不会被识别。</Help>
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
            <label>
              <span>API Key</span>
              <input
                type="password"
                spellCheck={false}
                autoComplete="off"
                value={key}
                onChange={(e) => {
                  setKey(e.target.value);
                  setDirty(true);
                }}
                placeholder={saved.hasKey ? "已保存（留空则不变）" : "本机服务可留空"}
              />
            </label>
            <div className="tr-row">
              <span>模型</span>
              <span className="tr-model">
                <Combo
                  editable
                  ariaLabel="模型"
                  value={draft.model}
                  options={models}
                  onChange={(m) => edit({ model: m })}
                  placeholder="deepseek-flash"
                  emptyHint="先点右边的「获取模型」，从服务商读取可用的模型"
                  openSignal={openModels}
                />
                <button className="btn small" disabled={!draft.baseUrl.trim() || loadingModels} onClick={() => void fetchModels()}>
                  {loadingModels ? "获取中…" : "获取模型"}
                </button>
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
                用 AI 识别图片里的文字
                <Help>
                  识别文字和截图翻译时，把图片本身发给上面的服务，让能看图的模型来读，手写、艺术字、韩文等更准，但图片会离开电脑。需要支持看图的模型，例如 qwen-vl-max、glm-4v、doubao-vision；DeepSeek 不能看图。原位翻译仍在本机找文字位置。
                </Help>
              </span>
              <input type="checkbox" role="switch" checked={!!saved.aiOcr} onChange={(e) => void t.setAiOcr(e.target.checked, visionModel)} />
            </label>
            {saved.aiOcr && (
              <div className="tr-row">
                <span>看图模型</span>
                <span className="tr-model">
                  <Combo
                    editable
                    ariaLabel="看图模型"
                    value={visionModel}
                    options={models}
                    onChange={(m) => setVisionModel(m)}
                    placeholder={draft.model ? `留空用 ${draft.model}` : "例如 qwen-vl-max"}
                    emptyHint="先点上面的「获取模型」"
                  />
                  <button className="btn small" disabled={visionModel.trim() === (saved.visionModel ?? "")} onClick={() => void t.setAiOcr(true, visionModel)}>
                    保存
                  </button>
                </span>
              </div>
            )}
            {saved.aiOcr && <small className="warn">开启后，识别文字和截图翻译会把图片上传到 {draft.baseUrl || "你填的接口"}。</small>}
            <div className="addon">
              <small>
                API Key 存在系统凭据里
                <Help>保存在 Windows 凭据管理器，不写入任何文件。</Help>
              </small>
              <span className="snip-key">
                {saved.hasKey && (
                  <button className="btn small" onClick={() => void t.save(savedDraft, "")}>
                    删除 Key
                  </button>
                )}
                <button className="btn small primary" disabled={!dirty || !customReady} onClick={() => void saveCustom()}>
                  保存
                </button>
              </span>
            </div>
          </div>
        )}
        <div className="addon">
          <small className={t.note ? (t.note.ok ? "ok" : "warn") : ""}>{t.note ? t.note.text : dirty ? "有未保存的修改，测试时会先保存" : ""}</small>
          <button className="btn small" disabled={t.testing || (draft.provider === "custom" && !customReady)} onClick={() => void test()}>
            {t.testing ? "测试中…" : "测试"}
          </button>
        </div>
      </div>
    </section>
  );
}
