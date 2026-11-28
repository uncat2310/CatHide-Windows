import { Dialog } from "./Dialog";

/** Two-button confirmation (replacement for the Mac app's .alert). */
export function ConfirmDialog(p: { title: string; message: string; confirmLabel: string; danger?: boolean; onConfirm: () => void; onCancel: () => void }) {
  return (
    <Dialog title={p.title} message={p.message} onCancel={p.onCancel}>
      <button className={p.danger ? "btn danger-fill" : "btn primary"} onClick={p.onConfirm}>
        {p.confirmLabel}
      </button>
      <button className="btn" autoFocus onClick={p.onCancel}>
        取消
      </button>
    </Dialog>
  );
}
