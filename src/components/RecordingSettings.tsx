import { Folder } from "lucide-react";
import { useEffect, useState } from "react";
import type { AppPrefs } from "../lib/appPrefs";
import { Combo } from "./Combo";
import { Help } from "./Help";

const sound = ["静音", "系统声音", "麦克风", "系统声音与麦克风"];
const cursor = ["显示", "显示指针与点击效果", "隐藏"];
const delays = [0, 3, 5, 10];
const countdown = delays.map(n => n ? n + " 秒" : "关闭");
const codecs = ["H.264（兼容性高）", "HEVC（体积小）"];
const folders = ["在资源管理器中打开", "更改位置…", "恢复默认位置"];

interface RecordingSupport { hevc: boolean; effective: number[] }

function Segments({ label, values, selected, enabled, choose }: {
  label: string; values: number[]; selected: number; enabled: (n: number) => boolean; choose: (n: number) => void;
}) {
  return (
    <div className="switch-row">
      <span>{label}</span>
      <div className="rec-segments" role="radiogroup" aria-label={label}>
        {values.map(n => (
          <label key={n}>
            <input type="radio" name={label} disabled={!enabled(n)} checked={n === selected} onChange={() => choose(n)} />
            <span>{n === 1440 ? "2K" : n >= 720 ? n + "p" : n + " fps"}</span>
          </label>
        ))}
      </div>
    </div>
  );
}

export function RecordingSettings({ prefs }: { prefs: AppPrefs }) {
  const [support, setSupport] = useState<RecordingSupport | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let active = true;
    void import("@tauri-apps/api/core").then(({ invoke }) => invoke<RecordingSupport>("recording_support"))
      .then(caps => { if (active) setSupport(caps); })
      .catch(e => { if (active) setError(typeof e === "string" ? e : "无法检测编码器，请重新打开录屏设置。"); });
    return () => { active = false; };
  }, []);

  // Older saved profile indices keep their original meaning. Match both axes by value.
  const { recProfiles, recQuality, recDir, setRecord } = prefs;
  const profile = recProfiles[support?.effective[recQuality] ?? recQuality] ?? recProfiles[1];
  if (!profile) return null;
  const [height, fps, h264MB, hevcMB] = profile;
  function indexFor(h: number, f: number) {
    return recProfiles.findIndex(([sh, rate], i) => sh === h && rate === f && support?.effective[i] === i);
  }
  const software = support?.effective.some((q, i) => i !== q);
  const useHEVC = prefs.recHevc && support?.hevc;
  const folderName = /^[a-z]:[\\/]?$/i.test(recDir) ? recDir : recDir.split(/[\\/]/).filter(Boolean).pop() || recDir;

  return (
    <>
      <section className="settings-sec">
        <div className="sec-head">
          <h3>画质<Help>2K 为 2560 × 1440。小选区保留原尺寸，实际帧率和体积取决于屏幕、画面和编码器。</Help></h3>
          {support && <output>全屏约 {useHEVC ? hevcMB : h264MB} MB/分钟</output>}
        </div>
        <div className="sc-card">
          <Segments label="分辨率" values={[720, 1080, 1440]} selected={height}
            enabled={h => indexFor(h, fps) >= 0} choose={h => setRecord({ recQuality: indexFor(h, fps) })} />
          <Segments label="帧率" values={[30, 60, 120]} selected={fps}
            enabled={f => indexFor(height, f) >= 0} choose={f => setRecord({ recQuality: indexFor(height, f) })} />
          <div className="switch-row">
            <span>编码</span>
            {support?.hevc ? (
              <Combo ariaLabel="录屏编码" value={codecs[Number(useHEVC)]} options={codecs}
                onChange={v => setRecord({ recHevc: v === codecs[1] })} />
            ) : (
              <span className="rec-codec" aria-busy={!support && !error}
                data-tip={software ? "软件编码最高支持 1080p 30 fps" : support ? "未检测到 HEVC 硬件编码器" : undefined}>
                {error ? "不可用" : !support ? "检测中…" : software ? "H.264（软件编码）" : codecs[0]}
              </span>
            )}
          </div>
        </div>
        {error && <small className="warn" role="alert">{error}</small>}
      </section>
      <section className="settings-sec">
        <h3>录制选项</h3>
        <div className="sc-card">
          <div className="switch-row">
            <span>声音</span>
            <Combo ariaLabel="录屏声音" value={sound[Number(prefs.recSystem) + 2 * Number(prefs.recMic)]} options={sound}
              onChange={v => {
                const i = sound.indexOf(v);
                setRecord({ recSystem: !!(i & 1), recMic: !!(i & 2) });
              }} />
          </div>
          <div className="switch-row">
            <span>鼠标指针<Help>单独录制窗口时不显示点击效果。</Help></span>
            <Combo ariaLabel="录屏鼠标" value={cursor[prefs.recCursor] ?? cursor[0]} options={cursor}
              onChange={v => setRecord({ recCursor: cursor.indexOf(v) })} />
          </div>
          <div className="switch-row">
            <span>倒计时</span>
            <Combo ariaLabel="录屏倒计时" value={countdown[delays.indexOf(prefs.recCountdown)] ?? countdown[0]}
              options={countdown} onChange={v => setRecord({ recCountdown: delays[countdown.indexOf(v)] })} />
          </div>
        </div>
      </section>
      <section className="settings-sec">
        <div className="sc-card">
          <div className="switch-row">
            <span>保存到</span>
            <Combo ariaLabel={"录屏保存位置：" + recDir} value={folderName}
              format={v => v === folderName ? <span className="rec-folder" data-tip={recDir}><Folder size={15} /><span>{v}</span></span> : v}
              options={prefs.recDirCustom ? folders : folders.slice(0, 2)}
              onChange={v => v === folders[0] ? prefs.openRecordDir() : v === folders[1] ? prefs.pickRecordDir() : prefs.resetRecordDir()} />
          </div>
        </div>
        {prefs.recMessage && <small className="warn" role="alert">{prefs.recMessage}</small>}
        <small>录制结束后自动复制 MP4 文件。</small>
      </section>
    </>
  );
}
