import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { IconCheck, IconChevronDown, IconSearch } from "./icons/Icons";

export interface SelectOption {
  value: string;
  label: string;
  description?: string;
}

export interface SelectProps {
  id?: string;
  value: string;
  options: SelectOption[];
  onChange: (value: string) => void;
  placeholder?: string;
  searchable?: boolean;
  searchPlaceholder?: string;
  ariaLabel?: string;
  testId?: string;
  size?: "md" | "sm";
  disabled?: boolean;
  className?: string;
}

interface PopoverPosition {
  top?: number;
  bottom?: number;
  left: number;
  width: number;
  maxHeight: number;
}

export default function Select({
  id,
  value,
  options,
  onChange,
  placeholder = "Select...",
  searchable,
  searchPlaceholder = "Search models...",
  ariaLabel,
  testId,
  size = "md",
  disabled = false,
  className = "",
}: SelectProps) {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [highlightedIndex, setHighlightedIndex] = useState(0);
  const [position, setPosition] = useState<PopoverPosition | null>(null);

  const listboxId = useId();
  const triggerRef = useRef<HTMLButtonElement | null>(null);
  const popoverRef = useRef<HTMLDivElement | null>(null);
  const searchInputRef = useRef<HTMLInputElement | null>(null);
  const optionRefs = useRef<Array<HTMLButtonElement | null>>([]);

  // Ensure the active value is always representable even if it came from a legacy config.
  const normalizedOptions = useMemo<SelectOption[]>(() => {
    if (!value || options.some((opt) => opt.value === value)) {
      return options;
    }
    return [{ value, label: value, description: "Current selection" }, ...options];
  }, [options, value]);

  const isSearchable = searchable ?? normalizedOptions.length > 8;

  const filteredOptions = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return normalizedOptions;
    return normalizedOptions.filter(
      (opt) =>
        opt.label.toLowerCase().includes(q) ||
        opt.value.toLowerCase().includes(q) ||
        (opt.description || "").toLowerCase().includes(q),
    );
  }, [normalizedOptions, query]);

  const selectedOption = useMemo(
    () => normalizedOptions.find((opt) => opt.value === value),
    [normalizedOptions, value],
  );

  const computePosition = () => {
    const trigger = triggerRef.current;
    if (!trigger) return;
    const rect = trigger.getBoundingClientRect();
    const vw = window.innerWidth || 1200;
    const vh = window.innerHeight || 800;
    const margin = 12;
    const gap = 6;

    const preferredMinWidth = isSearchable ? Math.max(rect.width, 300) : rect.width;
    const width = Math.min(preferredMinWidth, vw - margin * 2);
    const left = Math.max(margin, Math.min(rect.left, vw - width - margin));

    const spaceBelow = vh - rect.bottom - margin - gap;
    const spaceAbove = rect.top - margin - gap;
    const flipUp = spaceBelow < 220 && spaceAbove > spaceBelow;

    if (flipUp) {
      setPosition({
        bottom: vh - rect.top + gap,
        left,
        width,
        maxHeight: Math.min(340, Math.max(150, spaceAbove)),
      });
    } else {
      setPosition({
        top: rect.bottom + gap,
        left,
        width,
        maxHeight: Math.min(340, Math.max(150, spaceBelow)),
      });
    }
  };

  useLayoutEffect(() => {
    if (!open) return;
    computePosition();
  }, [open, isSearchable]);

  useEffect(() => {
    if (!open) return;

    const selectedIdx = filteredOptions.findIndex((opt) => opt.value === value);
    setHighlightedIndex(selectedIdx >= 0 ? selectedIdx : 0);

    if (isSearchable) {
      requestAnimationFrame(() => searchInputRef.current?.focus());
    }

    const onMouseDown = (ev: MouseEvent) => {
      const target = ev.target as Node;
      if (triggerRef.current?.contains(target) || popoverRef.current?.contains(target)) {
        return;
      }
      setOpen(false);
    };

    const onResize = () => computePosition();

    const onScroll = (ev: Event) => {
      if (popoverRef.current && ev.target instanceof Node && popoverRef.current.contains(ev.target)) {
        return;
      }
      computePosition();
    };

    window.addEventListener("mousedown", onMouseDown);
    window.addEventListener("resize", onResize);
    window.addEventListener("scroll", onScroll, true);
    return () => {
      window.removeEventListener("mousedown", onMouseDown);
      window.removeEventListener("resize", onResize);
      window.removeEventListener("scroll", onScroll, true);
    };
  }, [open]);

  // Keep highlight index in range whenever filter query narrows options.
  useEffect(() => {
    if (!open) return;
    setHighlightedIndex((prev) => {
      if (filteredOptions.length === 0) return 0;
      return Math.min(prev, filteredOptions.length - 1);
    });
  }, [filteredOptions.length, open]);

  // Scroll highlighted option into view on keyboard navigation.
  useEffect(() => {
    if (!open) return;
    optionRefs.current[highlightedIndex]?.scrollIntoView?.({ block: "nearest" });
  }, [highlightedIndex, open]);

  const closeAndRefocus = () => {
    setOpen(false);
    setQuery("");
    requestAnimationFrame(() => triggerRef.current?.focus());
  };

  const commitOption = (opt: SelectOption) => {
    onChange(opt.value);
    closeAndRefocus();
  };

  const handleOpenToggle = () => {
    if (disabled) return;
    if (open) {
      setOpen(false);
      setQuery("");
    } else {
      setQuery("");
      setOpen(true);
    }
  };

  const handleNavigationKeyDown = (e: React.KeyboardEvent) => {
    if (!open) {
      if (e.key === "ArrowDown" || e.key === "ArrowUp" || e.key === "Enter" || e.key === " ") {
        e.preventDefault();
        setQuery("");
        setOpen(true);
      }
      return;
    }

    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      closeAndRefocus();
    } else if (e.key === "ArrowDown") {
      e.preventDefault();
      if (filteredOptions.length > 0) {
        setHighlightedIndex((prev) => (prev + 1) % filteredOptions.length);
      }
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      if (filteredOptions.length > 0) {
        setHighlightedIndex((prev) => (prev - 1 + filteredOptions.length) % filteredOptions.length);
      }
    } else if (e.key === "Home") {
      e.preventDefault();
      setHighlightedIndex(0);
    } else if (e.key === "End") {
      e.preventDefault();
      if (filteredOptions.length > 0) {
        setHighlightedIndex(filteredOptions.length - 1);
      }
    } else if (e.key === "Enter") {
      e.preventDefault();
      const target = filteredOptions[highlightedIndex];
      if (target) commitOption(target);
    } else if (e.key === "Tab") {
      setOpen(false);
      setQuery("");
    }
  };

  const portalTarget = typeof document !== "undefined" ? document.body : null;

  return (
    <>
      <button
        ref={triggerRef}
        id={id}
        type="button"
        role="combobox"
        data-testid={testId}
        data-value={value}
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-controls={open ? listboxId : undefined}
        aria-label={ariaLabel}
        disabled={disabled}
        onClick={handleOpenToggle}
        onKeyDown={handleNavigationKeyDown}
        className={`v2-select-trigger ${size === "sm" ? "v2-select-trigger-sm" : ""} ${open ? "is-open" : ""} ${className}`}
      >
        <span className="truncate flex-1 text-left">
          {selectedOption ? selectedOption.label : placeholder}
        </span>
        <IconChevronDown
          size={14}
          className={`shrink-0 v2-select-chevron ${open ? "is-open" : ""}`}
        />
      </button>

      {open &&
        portalTarget &&
        createPortal(
          <div
            ref={popoverRef}
            data-testid={testId ? `${testId}-popover` : undefined}
            className="v2-select-popover"
            style={{
              position: "fixed",
              top: position?.top,
              bottom: position?.bottom,
              left: position?.left ?? 12,
              width: position?.width ?? 280,
              maxHeight: position?.maxHeight ?? 320,
            }}
            onKeyDown={handleNavigationKeyDown}
          >
            {isSearchable && (
              <div className="v2-select-search-wrap">
                <IconSearch size={13} className="shrink-0" style={{ color: "var(--text-muted)" }} />
                <input
                  ref={searchInputRef}
                  type="text"
                  data-testid={testId ? `${testId}-search` : undefined}
                  value={query}
                  onChange={(e) => {
                    setQuery(e.target.value);
                    setHighlightedIndex(0);
                  }}
                  placeholder={searchPlaceholder}
                  className="v2-select-search-input"
                  aria-label={searchPlaceholder}
                />
                {query && (
                  <span className="text-[10.5px] tabular-nums shrink-0" style={{ color: "var(--text-muted)" }}>
                    {filteredOptions.length}
                  </span>
                )}
              </div>
            )}

            <div
              id={listboxId}
              role="listbox"
              aria-label={ariaLabel || placeholder}
              className="v2-select-list"
            >
              {filteredOptions.length === 0 ? (
                <div className="px-3 py-4 text-center text-[12px]" style={{ color: "var(--text-muted)" }}>
                  No matching options
                </div>
              ) : (
                filteredOptions.map((opt, idx) => {
                  const selected = opt.value === value;
                  const highlighted = idx === highlightedIndex;
                  return (
                    <button
                      key={opt.value}
                      ref={(el) => {
                        optionRefs.current[idx] = el;
                      }}
                      type="button"
                      role="option"
                      aria-selected={selected}
                      data-value={opt.value}
                      data-highlighted={highlighted ? "true" : "false"}
                      onMouseEnter={() => setHighlightedIndex(idx)}
                      onClick={() => commitOption(opt)}
                      className="v2-select-option"
                    >
                      <span className="w-4 mt-0.5 shrink-0 flex items-center justify-center">
                        {selected && <IconCheck size={13} style={{ color: "var(--accent)" }} />}
                      </span>
                      <span className="min-w-0 flex-1 flex flex-col">
                        <span className="truncate font-medium leading-snug">{opt.label}</span>
                        {opt.description && (
                          <span
                            className="truncate text-[11px] tabular-nums leading-tight mt-0.5"
                            style={{ color: "var(--text-muted)" }}
                          >
                            {opt.description}
                          </span>
                        )}
                      </span>
                    </button>
                  );
                })
              )}
            </div>
          </div>,
          portalTarget,
        )}
    </>
  );
}
