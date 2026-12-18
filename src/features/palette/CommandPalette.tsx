import { useEffect, useRef, useState } from "react";
import { IconSearch } from "../../components/icons/Icons";
import { getPlatform } from "../../core/platforms";
import type { SavedEnvironment } from "../../core/types";

interface PaletteItem {
  id: string;
  label: string;
  hint?: string;
  onSelect: () => void;
}

interface CommandPaletteProps {
  open: boolean;
  environments: SavedEnvironment[];
  onClose: () => void;
  onSelectEnvironment: (envId: string) => void;
  onNewChat: () => void;
  onOpenSetup: () => void;
  onRefreshManifest: () => void;
  onToggleInspector: () => void;
}

export default function CommandPalette({
  open,
  environments,
  onClose,
  onSelectEnvironment,
  onNewChat,
  onOpenSetup,
  onRefreshManifest,
  onToggleInspector,
}: CommandPaletteProps) {
  const [query, setQuery] = useState("");
  const inputRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    if (open) {
      setQuery("");
      window.setTimeout(() => inputRef.current?.focus(), 10);
    }
  }, [open]);

  if (!open) return null;

  const items: PaletteItem[] = [
    ...environments.map((env) => ({
      id: `env:${env.id}`,
      label: `Switch to ${getPlatform(env.platform).name} (${env.name})`,
      hint: env.type === "cloud" ? "Remote SSH" : "Local",
      onSelect: () => onSelectEnvironment(env.id),
    })),
    { id: "action:new-chat", label: "New conversation", hint: "Workspace", onSelect: onNewChat },
    { id: "action:setup", label: "Open Setup Studio", hint: "Install / Configure", onSelect: onOpenSetup },
    { id: "action:inspector", label: "Toggle Inspector", hint: "Settings & Health", onSelect: onToggleInspector },
    { id: "action:refresh-models", label: "Refresh remote model manifest", hint: "Models", onSelect: onRefreshManifest },
  ];

  const q = query.trim().toLowerCase();
  const visible = q
    ? items.filter((item) => item.label.toLowerCase().includes(q) || (item.hint || "").toLowerCase().includes(q))
    : items;

  return (
    <div
      data-testid="v2-command-palette"
      className="fixed inset-0 z-50 flex items-start justify-center pt-[14vh] px-4"
      style={{ background: "rgba(0, 0, 0, 0.45)" }}
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div
        className="w-full max-w-[480px] rounded-xl overflow-hidden"
        style={{
          background: "var(--bg-surface)",
          boxShadow: "var(--shadow-popover)",
        }}
      >
        <div
          className="flex items-center gap-2.5 px-3.5 py-2.5 border-b"
          style={{ borderColor: "var(--border-subtle)" }}
        >
          <IconSearch size={15} style={{ color: "var(--text-muted)" }} />
          <input
            ref={inputRef}
            data-testid="palette-input"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Escape") onClose();
              if (e.key === "Enter" && visible[0]) {
                visible[0].onSelect();
                onClose();
              }
            }}
            placeholder="Jump to environment or run action..."
            className="flex-1 bg-transparent border-0 text-[13.5px] focus:outline-none"
            style={{ color: "var(--text-primary)" }}
          />
        </div>
        <div className="max-h-[300px] overflow-y-auto p-1.5">
          {visible.length === 0 ? (
            <div className="px-3 py-6 text-center text-[12.5px]" style={{ color: "var(--text-muted)" }}>
              No matching commands
            </div>
          ) : (
            visible.map((item) => (
              <button
                key={item.id}
                type="button"
                onClick={() => {
                  item.onSelect();
                  onClose();
                }}
                className="w-full flex items-center justify-between px-3 py-2 rounded-lg text-left text-[13px] cursor-pointer border-0 bg-transparent hover:bg-[var(--bg-surface-hover)]"
                style={{ color: "var(--text-primary)" }}
              >
                <span className="truncate">{item.label}</span>
                {item.hint && (
                  <span className="text-[11px] shrink-0 ml-2" style={{ color: "var(--text-muted)" }}>
                    {item.hint}
                  </span>
                )}
              </button>
            ))
          )}
        </div>
      </div>
    </div>
  );
}
