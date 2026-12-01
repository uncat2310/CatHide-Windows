import { useEffect, type ReactNode } from "react";
import { Glass } from "./Glass";

/** Modal glass card on a light scrim; Escape or a click on the scrim cancels. */
export function Dialog({ title, message, onCancel, children }: { title: string; message: string; onCancel: () => void; children: ReactNode }) {
  useEffect(() => {
    const key = (e: KeyboardEvent) => e.key === "Escape" && onCancel();
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [onCancel]);
  return (
    <div className="scrim" onPointerDown={(e) => e.target === e.currentTarget && onCancel()}>
      <Glass className="dialog" radius={18} frost={0.65} role="alertdialog" aria-labelledby="dialog-title" aria-describedby="dialog-msg">
        <h2 id="dialog-title">{title}</h2>
        <p id="dialog-msg">{message}</p>
        <div className="dialog-buttons">{children}</div>
      </Glass>
    </div>
  );
}
