import { useEffect, useRef, useState } from "react";
import { Trash2 } from "lucide-react";
import { PRESETS, useTranslateConfig, type TranslateConfig } from "../lib/translate";
import { Combo } from "./Combo";
import { Help } from "./Help";

type Draft = Omit<TranslateConfig, "hasKey">;
const index = "哔哩哔哩";
const manual = "自定义接口";
const services = [index, ...PRESETS.map(p => p.name), manual];
const indexModels: Record<TranslateConfig["indexModel"], string> = {
  "2B": "快速 · 2B", "9B": "均衡 · 9B", "35B-A3B": "35B-A3B",
};

export function TranslateSettings() {
  const t = useTranslateConfig();
  const [draft, setDraft] = useState<Draft | null>(null);
  const [customAddress, setCustomAddress] = useState(false);
  const [key, setKey] = useState("");
  const [models, setModels] = useState<string[]>([]);
  const [hint, setHint] = useState("");
  const [confirmDelete, setConfirmDelete] = useState(false);
  const request = useRef(0);
  useEffect(() => {
    if (!confirmDelete) return;
    const id = setTimeout(() => setConfirmDelete(false), 3500);
    return () => clearTimeout(id);
  }, [confirmDelete]);

  if (!t.cfg) return null;
  const saved = t.cfg;
  const state = draft ?? saved;
  const custom = state.provider === "custom";
  const vision = custom && state.aiOcr;
  const preset = PRESETS.find(p => p.url === state.baseUrl);
  const service = !custom ? index : customAddress || !preset ? manual : preset.name;
  const ready = !custom || (!!state.baseUrl.trim() && !!state.model.trim());
  const hasKey = saved.hasKey && saved.baseUrl === state.baseUrl;
  const changed = !!key.trim() || !!draft;
  const local = /^https?:\/\/(localhost|127\.0\.0\.1|\[::1\])([:/]|$)/i.test(state.baseUrl);
  const keyPrompt = hasKey ? "留空沿用已存密钥" : local ? "可留空" : "输入密钥";
  const clearList = () => {
    request.current++;
    setModels([]);
    setHint("");
    setConfirmDelete(false);
  };
  const edit = (patch: Partial<Draft>) => {
    setDraft({ ...state, ...patch });
    t.setNote(null);
  };
  const selectService = (name: string) => {
    const next = PRESETS.find(p => p.name === name);
    clearList();
    setKey("");
    setCustomAddress(name === manual);
    if (!next || next.url === state.baseUrl) {
      edit({ provider: name === index ? "bilibili" : "custom" });
    } else {
      edit({ provider: "custom", baseUrl: next.url, model: next.model ?? "", thinking: false, aiOcr: false });
    }
  };
  const loadModels = async () => {
    if (!state.baseUrl.trim()) return setHint("请先填写接口地址");
    const id = ++request.current;
    setHint("正在获取模型…");
    try {
      const list = await t.models(state.baseUrl, key);
      if (request.current === id) {
        setModels(list);
        setHint(list.length ? "" : "可直接输入模型名");
      }
    } catch {
      if (request.current === id) {
        setModels([]);
        setHint("未获取到模型，请手动输入");
      }
    }
  };
  const save = async (remove = false) => {
    if (remove && !confirmDelete) {
      setConfirmDelete(true);
      return false;
    }
    const ok = await t.save(state, remove ? "" : custom && key.trim() ? key.trim() : undefined);
    if (ok) {
      clearList();
      setDraft(null);
      setKey("");
      t.setNote({ ok: true, text: remove ? "已删除密钥" : "已保存" });
    }
    return ok;
  };

  return (
    <section className="settings-sec">
      <div className="switch-row stacked tr-settings">
        <div className="tr-fields" inert={t.testing}>
          <div className="tr-row">
            <span>翻译服务</span>
            <Combo ariaLabel="翻译服务" value={service} options={services} onChange={selectService} />
          </div>
          {!custom && (
            <div className="tr-row">
              <span>模型</span>
              <Combo ariaLabel="模型" value={indexModels[state.indexModel]} options={Object.values(indexModels)}
                onChange={choice => {
                  const code = (Object.keys(indexModels) as Draft["indexModel"][]).find(id => indexModels[id] === choice);
                  if (code) edit({ indexModel: code });
                }} />
            </div>
          )}
          {service === manual && (
            <label>
              <span>接口地址</span>
              <input type="text" spellCheck={false} value={state.baseUrl} placeholder="https://…/v1"
                onChange={e => {
                  clearList();
                  setKey("");
                  setCustomAddress(true);
                  edit({ baseUrl: e.target.value, aiOcr: false });
                }} />
            </label>
          )}
          {custom && (
            <>
              <div className="tr-row">
                <span>API 密钥</span>
                <span className="tr-model">
                  <input type="password" aria-label="API 密钥" spellCheck={false} autoComplete="off"
                    value={key} placeholder={keyPrompt}
                    onChange={e => { clearList(); setKey(e.target.value); t.setNote(null); }} />
                  {hasKey && (
                    <button className={confirmDelete ? "btn small danger" : "icon-btn"} aria-label="删除密钥" data-tip="删除已存密钥并保存"
                      onClick={() => void save(true)}>
                      {confirmDelete ? "确认删除" : <Trash2 size={15} />}
                    </button>
                  )}
                </span>
              </div>
              <div className="tr-row">
                <span>模型</span>
                <span className="tr-model">
                  <Combo editable ariaLabel="模型" value={state.model} options={models} onChange={model => edit({ model })}
                    placeholder="选择或输入模型" emptyHint={hint || "可直接输入模型名"} onOpen={() => void loadModels()} />
                </span>
              </div>
            </>
          )}
        </div>
        {custom && (
          <div className="tr-fields" inert={t.testing}>
            <label className="tr-switch">
              <span>思考模式<Help>模型先推理再翻译，耗时较长。</Help></span>
              <input type="checkbox" role="switch" checked={state.thinking} onChange={e => edit({ thinking: e.target.checked })} />
            </label>
            <label className="tr-switch">
              <span>AI 识图</span>
              <input type="checkbox" role="switch" checked={state.aiOcr} onChange={e => edit({ aiOcr: e.target.checked })} />
            </label>
          </div>
        )}
        <small className="tr-privacy">{vision ? "识别与翻译会发送图片，打码仅在本机完成。" : "仅发送待译文字。"}</small>
        <div className="tr-actions">
          <small role="status" className={t.note ? (t.note.ok ? "ok" : "warn") : ""}>{t.note?.text}</small>
          <span className="snip-key">
            <button className="btn small" disabled={t.testing || !ready}
              onClick={() => void t.test(state, key)}
              data-tip={vision ? "发送一张随机数字测试图" : "发送一句测试文字"}>
              {t.testing ? "测试中…" : vision ? "测试识图" : "测试连接"}
            </button>
            <button className="btn small primary" disabled={t.testing || !changed || !ready} onClick={() => void save()}>保存</button>
          </span>
        </div>
      </div>
    </section>
  );
}
