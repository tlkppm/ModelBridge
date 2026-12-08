import type { KeyboardEvent } from "react";
import { CalendarRange } from "lucide-react";
import {
  Button,
  FormField,
  Input,
  ModelSelect,
  Popover,
  PopoverContent,
  PopoverTrigger,
  type ModelSelectOption,
} from "../../../components/ui";
import { cn } from "../../../shared/lib/cn";
import { formatTimeInput, parseTimeInput } from "../../../shared/utils/parseTimeInput";

export type OverviewRangePreset = "24h" | "7d" | "30d" | "all" | "custom";
export type QuickDurationPreset = "10m" | "1h" | "4h" | "today";

export interface OverviewTimeRangeFilterProps {
  value: OverviewRangePreset;
  quick: QuickDurationPreset | null;
  customOpen: boolean;
  customStart: string;
  customEnd: string;
  modelOptions: ModelSelectOption[];
  selectedModel: string;
  onSelect: (value: Exclude<OverviewRangePreset, "custom">) => void;
  onQuickSelect: (preset: QuickDurationPreset) => void;
  onCustomOpenChange: (open: boolean) => void;
  onCustomStartChange: (value: string) => void;
  onCustomEndChange: (value: string) => void;
  onSelectedModelChange: (value: string) => void;
  onCustomApply: () => void;
}

export function OverviewTimeRangeFilter({
  value,
  quick,
  customOpen,
  customStart,
  customEnd,
  modelOptions,
  selectedModel,
  onSelect,
  onQuickSelect,
  onCustomOpenChange,
  onCustomStartChange,
  onCustomEndChange,
  onSelectedModelChange,
  onCustomApply,
}: OverviewTimeRangeFilterProps) {
  const presets: Array<{ value: Exclude<OverviewRangePreset, "custom">; label: string }> = [
    { value: "24h", label: t("近24小时") },
    { value: "7d", label: t("近一周") },
    { value: "30d", label: t("近一个月") },
    { value: "all", label: t("全部") },
  ];

  const quickPresets: Array<{ value: QuickDurationPreset; label: string }> = [
    { value: "10m", label: t("近10分钟") },
    { value: "1h", label: t("近1小时") },
    { value: "4h", label: t("近4小时") },
    { value: "today", label: t("近1自然日") },
  ];

  const parsedStart = parseTimeInput(customStart);
  const parsedEnd = parseTimeInput(customEnd);
  const startInvalid = customStart.trim().length > 0 && parsedStart === null;
  const endInvalid = customEnd.trim().length > 0 && parsedEnd === null;
  const rangeInverted = parsedStart !== null && parsedEnd !== null && parsedStart >= parsedEnd;
  const customValid = parsedStart !== null && parsedEnd !== null && parsedStart < parsedEnd;

  const startError = startInvalid ? t("请输入有效的时间格式") : undefined;
  const endError = endInvalid
    ? t("请输入有效的时间格式")
    : rangeInverted
      ? t("开始时间须早于结束时间")
      : undefined;

  const startHint =
    !startInvalid && parsedStart !== null ? formatTimeInput(new Date(parsedStart)) : undefined;
  const endHint =
    !endInvalid && !rangeInverted && parsedEnd !== null
      ? formatTimeInput(new Date(parsedEnd))
      : undefined;

  const handleKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key === "Enter" && customValid) {
      event.preventDefault();
      onCustomApply();
    }
  };

  return (
    <div className="flex flex-wrap items-center gap-2" aria-label={t("概览时间范围")}>
      <div className="inline-flex items-center gap-0.5 rounded-lg border border-border-default bg-muted p-0.5">
        {presets.map((preset) => (
          <button
            key={preset.value}
            type="button"
            aria-pressed={value === preset.value}
            onClick={() => onSelect(preset.value)}
            className={cn(
              "h-8 rounded-md border px-3 text-[13px] font-medium whitespace-nowrap transition-colors outline-none focus-visible:ring-2 focus-visible:ring-accent/40",
              value === preset.value
                ? "border-border-default bg-elevated text-primary shadow-[var(--shadow-sm)]"
                : "border-transparent text-secondary hover:text-primary",
            )}
          >
            {preset.label}
          </button>
        ))}

        <Popover open={customOpen} onOpenChange={onCustomOpenChange}>
          <PopoverTrigger asChild>
            <button
              type="button"
              aria-pressed={value === "custom"}
              className={cn(
                "inline-flex h-8 items-center gap-1.5 rounded-md border px-3 text-[13px] font-medium whitespace-nowrap transition-colors outline-none focus-visible:ring-2 focus-visible:ring-accent/40",
                value === "custom"
                  ? "border-border-default bg-elevated text-primary shadow-[var(--shadow-sm)]"
                  : "border-transparent text-secondary hover:text-primary",
              )}
            >
              <CalendarRange className="h-3.5 w-3.5" />
              <span>{t("自定义")}</span>
            </button>
          </PopoverTrigger>
          <PopoverContent
            align="end"
            sideOffset={8}
            aria-label={t("自定义概览筛选")}
            className="w-[332px] max-w-[calc(100vw-32px)] space-y-3.5 p-4"
          >
            <div className="space-y-1.5">
              <div className="text-xs font-semibold text-primary">{t("快捷时间范围")}</div>
              <div className="grid grid-cols-2 gap-1.5">
                {quickPresets.map((preset) => (
                  <button
                    key={preset.value}
                    type="button"
                    aria-pressed={value === "custom" && quick === preset.value}
                    onClick={() => onQuickSelect(preset.value)}
                    className={cn(
                      "rounded-lg border px-2.5 py-1.5 text-xs font-medium transition-colors outline-none focus-visible:ring-2 focus-visible:ring-accent/40",
                      value === "custom" && quick === preset.value
                        ? "border-accent/40 bg-active text-accent"
                        : "border-border-subtle bg-muted text-secondary hover:border-border-default hover:text-primary",
                    )}
                  >
                    {preset.label}
                  </button>
                ))}
              </div>
            </div>

            <div className="space-y-2.5 border-t border-border-subtle pt-3">
              <FormField label={t("开始时间")} error={startError} hint={startHint}>
                <Input
                  type="text"
                  className="h-8 text-xs"
                  invalid={startInvalid}
                  placeholder={t("如：2026-08-23 09:00、1小时前")}
                  value={customStart}
                  onChange={(event) => onCustomStartChange(event.target.value)}
                  onKeyDown={handleKeyDown}
                />
              </FormField>

              <FormField label={t("结束时间")} error={endError} hint={endHint}>
                <Input
                  type="text"
                  className="h-8 text-xs"
                  invalid={endInvalid || rangeInverted}
                  placeholder={t("如：现在、2026-08-23 18:00")}
                  value={customEnd}
                  onChange={(event) => onCustomEndChange(event.target.value)}
                  onKeyDown={handleKeyDown}
                />
              </FormField>
            </div>

            <div className="flex items-center justify-end gap-2 border-t border-border-subtle pt-3">
              <Button variant="ghost" size="xs" onClick={() => onCustomOpenChange(false)}>
                {t("取消")}
              </Button>
              <Button variant="primary" size="xs" disabled={!customValid} onClick={onCustomApply}>
                {t("应用")}
              </Button>
            </div>
          </PopoverContent>
        </Popover>
      </div>

      <ModelSelect
        size="sm"
        value={selectedModel}
        onChange={onSelectedModelChange}
        options={modelOptions}
        emptyOptionLabel={t("全部模型")}
        ariaLabel={t("模型")}
        className="w-[216px]"
      />
    </div>
  );
}
