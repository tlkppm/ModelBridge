import { Check, Sparkles } from "lucide-react";
import type { ModelType } from "../../shared/api";
import {
  modelPresets,
  presetEndpoint,
  trimTrailingSlash,
  type ModelPreset,
} from "../../shared/utils/modelPresets";
import { BrandIcon, Tooltip, type ModelBrandKey } from "../../components/ui";
import { cn } from "../../shared/lib/cn";

const PRESET_BRAND_MAP: Record<string, ModelBrandKey> = {
  zhipu: "zhipu",
  kimi: "kimi",
  deepseek: "deepseek",
  volcengine: "volcengine",
  minimax: "minimax",
};

export function CursorPresetChips({
  type,
  baseUrl,
  onPick,
}: {
  type: ModelType;
  baseUrl: string;
  onPick: (preset: ModelPreset) => void;
}) {
  const normalizedBaseUrl = trimTrailingSlash(baseUrl.trim());

  return (
    <div className="rounded-xl border border-border-default bg-surface px-4 py-3.5">
      <div className="mb-2.5 flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-1.5 text-[13px] font-medium text-primary">
          <Sparkles className="h-3.5 w-3.5 text-accent" />
          <span>{t("常用预设")}</span>
        </div>
        <span className="text-xs text-subtle">
          {t("点击按当前协议自动填充端点与推荐模型")}
        </span>
      </div>
      <div className="flex flex-wrap gap-2">
        {modelPresets.map((preset) => {
          const active =
            normalizedBaseUrl.length > 0 &&
            normalizedBaseUrl === trimTrailingSlash(presetEndpoint(preset, type).baseUrl);
          const brand = PRESET_BRAND_MAP[preset.key];
          return (
            <Tooltip key={preset.key} content={preset.keyHint}>
              <button
                type="button"
                aria-pressed={active}
                onClick={() => onPick(preset)}
                className={cn(
                  "inline-flex items-center gap-2 rounded-lg border px-3 py-1.5 text-[13px] font-medium transition-all outline-none focus-visible:ring-2 focus-visible:ring-accent/50",
                  active
                    ? "border-accent bg-accent-soft text-accent shadow-[var(--shadow-sm)]"
                    : "border-border-default bg-elevated text-secondary hover:border-border-strong hover:bg-hover hover:text-primary",
                )}
              >
                {brand ? (
                  <BrandIcon brand={brand} size="sm" />
                ) : (
                  <img
                    className="h-4 w-4 shrink-0 rounded-sm object-contain"
                    src={preset.icon}
                    alt=""
                  />
                )}
                <span>{preset.name}</span>
                {active && <Check className="h-3.5 w-3.5 shrink-0" />}
              </button>
            </Tooltip>
          );
        })}
      </div>
    </div>
  );
}
