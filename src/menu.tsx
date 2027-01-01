import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { Server } from "./api";

export type OpenMenu = (e: React.MouseEvent, s: Server) => void;
export type MenuAt = { x: number; y: number; s: Server };
export type MenuItem = { label: string; run: () => void };

/** Rechtsklick-Menü an der Maus. Schließt bei Klick, Escape und Scrollen. */
export function ContextMenu(p: { at: MenuAt; title: string; items: MenuItem[]; onClose: () => void }) {
  const ref = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState({ left: p.at.x, top: p.at.y });
  useLayoutEffect(() => {
    const r = ref.current!.getBoundingClientRect();
    setPos({
      left: Math.max(8, Math.min(p.at.x, window.innerWidth - r.width - 8)),
      top: Math.max(8, Math.min(p.at.y, window.innerHeight - r.height - 8)),
    });
    ref.current!.querySelector("button")?.focus();
  }, [p.at]);
  useEffect(() => {
    const away = (e: Event) => {
      if (!ref.current?.contains(e.target as Node)) p.onClose();
    };
    const key = (e: KeyboardEvent) => {
      const all = [...(ref.current?.querySelectorAll("button") ?? [])];
      const i = all.indexOf(document.activeElement as HTMLButtonElement);
      if (e.key === "Escape") p.onClose();
      else if (e.key === "ArrowDown") all[(i + 1) % all.length]?.focus();
      else if (e.key === "ArrowUp") all[(i - 1 + all.length) % all.length]?.focus();
      else return;
      e.preventDefault();
    };
    document.addEventListener("pointerdown", away);
    document.addEventListener("scroll", p.onClose, true);
    window.addEventListener("blur", p.onClose);
    window.addEventListener("keydown", key);
    return () => {
      document.removeEventListener("pointerdown", away);
      document.removeEventListener("scroll", p.onClose, true);
      window.removeEventListener("blur", p.onClose);
      window.removeEventListener("keydown", key);
    };
  }, [p.onClose]);
  return (
    <div className="ctx" role="menu" ref={ref} style={pos} onContextMenu={(e) => e.preventDefault()}>
      <b>{p.title}</b>
      {p.items.map((i) => (
        <button
          key={i.label}
          role="menuitem"
          onClick={() => {
            p.onClose();
            i.run();
          }}
        >
          {i.label}
        </button>
      ))}
    </div>
  );
}
