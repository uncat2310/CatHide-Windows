import type { CellReview } from "../lib/translate";
import { Copy, FileSpreadsheet, Table2, Text } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";

/** One editable grid shared by the screenshot popup and the editor. Keep both drafts
 * mounted when switching views. Read the inputs once, at copy/save time. */
export function TableResult({ table, review, children }: { table?: string[][] | null; review?: CellReview[]; children: ReactNode }) {
  const [plain, setPlain] = useState(false);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState("");
  const [hint, setHint] = useState("");
  const notes = useMemo(() => {
    const entries = new Map<number, string>();
    if (table && review) {
      for (const { row, col, original, uncertain } of review) {
        const value = table[row]?.[col];
        const message = value === original ? "请核对编号" : (uncertain ? "请核对，原识别为 " : "原识别为 ") + original;
        entries.set(row * table[0].length + col, message);
      }
    }
    return entries;
  }, [table, review]);
  const grid = useRef<HTMLTableElement>(null);
  useEffect(() => {
    if (!status) return;
    const id = setTimeout(() => setStatus(""), 3000);
    return () => clearTimeout(id);
  }, [status]);
  useEffect(() => {
    setPlain(false);
    setHint("");
    setStatus("");
  }, [table]);
  // Measure a bounded prefix, never thousands of rendered cells.
  const widths = useMemo(() => {
    if (!table?.length) return [];
    const sizes = table[0].map(() => 74);
    for (const row of table) row.forEach((s, i) => {
      let width = 24;
      for (const ch of s) {
        width += ch.charCodeAt(0) > 127 ? 14 : 8;
        if (width >= 226) break;
      }
      sizes[i] = Math.min(226, Math.max(sizes[i], width));
    });
    return sizes;
  }, [table]);
  if (!table?.[0]?.length) return children;
  const output = async (save: boolean) => {
    if (!grid.current || busy) return;
    const cells = Array.from(grid.current.rows, row => Array.from(row.querySelectorAll("input"), input => input.value));
    setBusy(true);
    setStatus("");
    try {
      const { invoke } = await import("@tauri-apps/api/core");
      if (save) {
        if (await invoke<boolean>("save_table", { cells })) setStatus("已保存 XLSX");
      } else {
        await invoke("copy_table", { cells });
        setStatus("已复制，可粘贴到 Excel");
      }
    } catch (e) {
      setStatus(String(e));
    } finally {
      setBusy(false);
    }
  };
  const columns = widths.length;
  const total = widths.reduce((sum, w) => sum + w, 0);
  return (
    <>
      <div className="ocr-view" role="group" aria-label="结果视图">
        <button aria-pressed={!plain} onClick={() => setPlain(false)}><Table2 size={14} />表格</button>
        <button aria-pressed={plain} onClick={() => setPlain(true)}><Text size={14} />文字</button>
        <span>{table.length + " 行 × " + columns + " 列"}</span>
      </div>
      <div className="ocr-grid" hidden={plain} style={{ containIntrinsicInlineSize: total + "px" }}>
        <table ref={grid} aria-label="识别出的表格" style={{ minWidth: total }}>
          <colgroup>{widths.map((width, i) => <col key={i} style={{ width: (100 * width / total) + "%" }} />)}</colgroup>
          <tbody>
            {table.map((row, i) => (
              <tr key={i}>
                {row.map((value, j) => {
                  const note = notes.get(i * columns + j);
                  return (
                    <td key={j}>
                      <input defaultValue={value} title={note ?? value} data-review={note ? "" : undefined}
                        aria-description={note}
                        onInput={e => {
                          const input = e.currentTarget;
                          input.title = input.value;
                          if (note) {
                            delete input.dataset.review;
                            input.removeAttribute("aria-description");
                            setHint("");
                          }
                        }}
                        onBlur={() => { if (note) setHint(""); }}
                        aria-label={`第 ${i + 1} 行第 ${j + 1} 列`} spellCheck={false}
                        onFocus={e => {
                          if (note && e.currentTarget.hasAttribute("data-review")) setHint(note);
                          e.currentTarget.scrollIntoView({ block: "nearest", inline: "nearest" });
                          e.currentTarget.select();
                        }}
                        onKeyDown={e => {
                          if (e.key === "Enter" && !e.nativeEvent.isComposing) {
                            e.preventDefault();
                            grid.current?.rows[i + (e.shiftKey ? -1 : 1)]?.cells[j]?.querySelector("input")?.focus();
                          }
                        }} />
                    </td>
                  );
                })}
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      {!plain && (
        <footer className="ocr-actions">
          <span role="status" title={status || hint}>{status || hint}</span>
          <button className="btn small" disabled={busy} onClick={() => void output(true)}><FileSpreadsheet size={14} />导出 XLSX</button>
          <button className="btn small primary" disabled={busy} onClick={() => void output(false)}><Copy size={14} />复制表格</button>
        </footer>
      )}
      <div className="ocr-plain" hidden={!plain}>{children}</div>
    </>
  );
}
