import { ChevronDown, Check } from "lucide-react";
import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";

interface Props {
  value: string;
  options: string[];
  format?: (value: string) => React.ReactNode;
  onChange: (value: string) => void;
  /** Free text allowed (model names); otherwise a plain pick-one list (providers). */
  editable?: boolean;
  placeholder?: string;
  /** Label for the empty choice of a pick-one list ("其他…"). */
  emptyLabel?: string;
  ariaLabel: string;
  /** Shown in the open list while there are no options at all. */
  emptyHint?: string;
  /** The list is being opened (e.g. to load the options when there are none yet). */
  onOpen?: () => void;
}

/**
 * Drop-down in the settings' own style. Opening it shows every option; typing (editable only)
 * narrows the list. Arrow keys move, Enter picks, Esc closes.
 */
export function Combo({ value, options, format, onChange, editable, placeholder, emptyLabel, ariaLabel, emptyHint, onOpen }: Props) {
  const [open, setOpen] = useState(false);
  /** What the user typed since opening: only then is the list filtered. */
  const [query, setQuery] = useState<string | null>(null);
  const [active, setActive] = useState(0);
  const box = useRef<HTMLDivElement>(null);
  const list = useRef<HTMLUListElement>(null);
  const listId = useId();

  const shown = useMemo(() => {
    const all = emptyLabel !== undefined ? ["", ...options] : options;
    if (!query) return all;
    const q = query.toLowerCase();
    return all.filter((o) => o.toLowerCase().includes(q));
  }, [options, query, emptyLabel]);

  useEffect(() => {
    if (!open) return;
    const close = (e: PointerEvent) => {
      if (!box.current?.contains(e.target as Node)) setOpen(false);
    };
    window.addEventListener("pointerdown", close, true);
    return () => window.removeEventListener("pointerdown", close, true);
  }, [open]);
  // A compact settings window may end just below its only field. Keep the
  // popup in the WebView's top layer, including in a scrolled settings tab.
  useLayoutEffect(() => {
    const menu = list.current, anchor = box.current;
    if (!open || !menu || !anchor || !menu.showPopover) return;
    menu.showPopover();
    const position = () => {
      const r = anchor.getBoundingClientRect();
      const above = r.top - 12, below = innerHeight - r.bottom - 12;
      const up = below < Math.min(232, menu.scrollHeight) && above > below;
      const width = Math.min(innerWidth - 16, Math.max(160, r.width));
      Object.assign(menu.style, {
        left: `${Math.max(8, Math.min(innerWidth - width - 8, r.right - width))}px`,
        width: `${width}px`, maxHeight: `${Math.min(232, Math.max(24, up ? above : below))}px`,
        top: up ? "auto" : `${r.bottom + 4}px`, bottom: up ? `${innerHeight - r.top + 4}px` : "auto",
      });
    };
    const scroll = (e: Event) => { if (e.target !== menu) setOpen(false); };
    position();
    const resize = new ResizeObserver(position);
    resize.observe(menu);
    resize.observe(anchor);
    window.addEventListener("resize", position);
    window.addEventListener("scroll", scroll, true);
    return () => {
      resize.disconnect();
      window.removeEventListener("resize", position);
      window.removeEventListener("scroll", scroll, true);
      if (menu.isConnected && menu.matches(":popover-open")) menu.hidePopover();
    };
  }, [open]);
  useLayoutEffect(() => {
    const menu = list.current;
    const item = menu?.querySelector<HTMLElement>(`[data-i="${active}"]`);
    if (!open || !menu || !item) return;
    const bottom = item.offsetTop + item.offsetHeight;
    if (item.offsetTop < menu.scrollTop) menu.scrollTop = item.offsetTop;
    else if (bottom > menu.scrollTop + menu.clientHeight) menu.scrollTop = bottom - menu.clientHeight;
  }, [active, open, shown.length]);

  const show = () => {
    setQuery(null);
    setActive(Math.max(0, (emptyLabel !== undefined ? ["", ...options] : options).indexOf(value)));
    setOpen(true);
    onOpen?.();
  };
  const pick = (v: string) => {
    onChange(v);
    setOpen(false);
    setQuery(null);
  };
  const key = (e: React.KeyboardEvent) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      if (!open) return show();
      setActive((a) => (shown.length ? (a + (e.key === "ArrowDown" ? 1 : -1) + shown.length) % shown.length : 0));
    } else if (e.key === "Enter" && open) {
      e.preventDefault();
      if (shown[active] !== undefined) pick(shown[active]);
    } else if (e.key === "Escape" && open) {
      e.preventDefault();
      e.stopPropagation();
      setOpen(false);
    }
  };
  const label = format ?? ((o: string) => (o === "" && emptyLabel !== undefined ? emptyLabel : o));

  return (
    <div className={open ? "combo open" : "combo"} ref={box} onKeyDown={key}
      onBlur={e => { if (!e.currentTarget.contains(e.relatedTarget)) setOpen(false); }}
    >
      {editable ? (
        <input
          type="text"
          spellCheck={false}
          value={value}
          placeholder={placeholder}
          aria-label={ariaLabel}
          aria-expanded={open}
          role="combobox"
          aria-controls={open ? listId : undefined}
          aria-activedescendant={open && shown[active] !== undefined ? `${listId}-${active}` : undefined}
          onChange={(e) => {
            onChange(e.target.value);
            setQuery(e.target.value);
            setActive(0);
            setOpen(true);
          }}
          onClick={() => (open ? setOpen(false) : show())}
        />
      ) : (
        <button type="button" className="combo-face" aria-label={ariaLabel} aria-description={value || emptyLabel} aria-expanded={open} aria-haspopup="listbox" aria-controls={open ? listId : undefined} onClick={() => (open ? setOpen(false) : show())}>
          {label(value) || placeholder}
        </button>
      )}
      <button type="button" className="combo-arrow" tabIndex={-1} aria-hidden="true" onClick={() => (open ? setOpen(false) : show())}>
        <ChevronDown size={14} strokeWidth={2.2} />
      </button>
      {open && (
        <ul className="combo-list" role="listbox" popover="manual" id={listId} aria-label={ariaLabel} ref={list}>
          {shown.length === 0 && <li className="combo-empty">{options.length ? "没有匹配的选项，可以直接使用输入的名字" : (emptyHint ?? "没有可选的项")}</li>}
          {shown.map((o, i) => (
            <li
              key={o || "__empty"}
              id={`${listId}-${i}`}
              aria-label={format ? o : undefined}
              data-i={i}
              role="option"
              aria-selected={o === value}
              className={[i === active && "active", o === value && "on"].filter(Boolean).join(" ")}
              onPointerEnter={() => setActive(i)}
              onPointerDown={(e) => {
                e.preventDefault();
                pick(o);
              }}
            >
              <span>{label(o)}</span>
              {o === value && <Check size={13} strokeWidth={2.4} />}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
