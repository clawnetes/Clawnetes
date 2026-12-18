import { useEffect, useState, type ReactNode } from "react";
import { getSavedKeysForProvider } from "../core/keyVault";
import { getProviderLabel } from "../core/modelManifest";
import type { SavedProviderKey } from "../core/types";
import Select from "./Select";
import { IconCheck } from "./icons/Icons";

const CUSTOM_SENTINEL = "__clawnetes_custom_key__";

interface ApiKeyPickerProps {
  provider: string;
  value: string;
  savedKeys: SavedProviderKey[];
  onChange: (nextKey: string) => void;
  inputId?: string;
  inputTestId?: string;
  selectTestId?: string;
  label?: string;
  placeholder?: string;
  rightSlot?: ReactNode;
}

export default function ApiKeyPicker({
  provider,
  value,
  savedKeys,
  onChange,
  inputId = "v2-api-key",
  inputTestId = "input-api-key",
  selectTestId = "select-saved-api-key",
  label,
  placeholder = "Paste provider API key (stored in local mode-600 config)",
  rightSlot,
}: ApiKeyPickerProps) {
  const providerKeys = getSavedKeysForProvider(savedKeys, provider);
  const matchingSaved = providerKeys.find((k) => k.apiKey === value) || null;
  const [customMode, setCustomMode] = useState(false);

  // Reset custom mode when provider changes so a newly selected provider can auto-fill its saved key.
  useEffect(() => {
    setCustomMode(false);
  }, [provider]);

  // Automatically select the most recent saved key for this provider when no key is filled yet.
  useEffect(() => {
    if (!customMode && !value.trim() && providerKeys.length > 0) {
      onChange(providerKeys[0].apiKey);
    }
  }, [customMode, value, providerKeys, onChange]);

  const usingSaved = Boolean(matchingSaved) && !customMode;
  const displayLabel = label || `${getProviderLabel(provider)} API Key`;

  const selectOptions = [
    ...providerKeys.map((k) => ({
      value: k.apiKey,
      label: `${k.masked} (${k.source})`,
      description: `Reuses saved ${getProviderLabel(provider)} key — no need to re-enter`,
    })),
    {
      value: CUSTOM_SENTINEL,
      label: "Enter a different API key...",
      description: "Paste another key for this agent",
    },
  ];

  return (
    <div className="space-y-1.5">
      <div className="flex items-center justify-between gap-2">
        <label htmlFor={inputId} className="text-[12px] font-medium" style={{ color: "var(--text-secondary)" }}>
          {displayLabel}
        </label>
        <div className="flex items-center gap-2">
          {usingSaved && matchingSaved && (
            <span
              data-testid="saved-key-badge"
              className="inline-flex items-center gap-1 text-[11px] font-medium"
              style={{ color: "var(--status-running)" }}
            >
              <IconCheck size={12} />
              <span>Reusing saved key ({matchingSaved.source})</span>
            </span>
          )}
          {rightSlot}
        </div>
      </div>

      {providerKeys.length > 0 && (
        <Select
          testId={selectTestId}
          ariaLabel={`Saved ${displayLabel}`}
          searchable={false}
          value={usingSaved ? value : CUSTOM_SENTINEL}
          options={selectOptions}
          onChange={(selected) => {
            if (selected === CUSTOM_SENTINEL) {
              setCustomMode(true);
              if (matchingSaved) {
                onChange("");
              }
            } else {
              setCustomMode(false);
              onChange(selected);
            }
          }}
        />
      )}

      {(providerKeys.length === 0 || !usingSaved) && (
        <input
          id={inputId}
          data-testid={inputTestId}
          type="password"
          className="v2-input"
          placeholder={placeholder}
          value={value}
          onChange={(e) => {
            setCustomMode(true);
            onChange(e.target.value);
          }}
        />
      )}
    </div>
  );
}
