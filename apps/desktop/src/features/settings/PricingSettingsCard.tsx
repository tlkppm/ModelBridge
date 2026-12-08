import { useEffect, useState } from "react";
import { CircleDollarSign, Pencil, RotateCcw } from "lucide-react";
import {
  Button,
  FormField,
  Input,
  SectionCard,
  notify,
} from "../../components/ui";
import type { TokenPricingSettings } from "../../shared/api";
import { appStore, DEFAULT_TOKEN_PRICING, useAppStore } from "../../shared/store/appStore";

type PricingDraft = {
  input_per_million: string;
  output_per_million: string;
  cache_read_per_million: string;
  cache_write_per_million: string;
};

function toDraft(pricing: TokenPricingSettings): PricingDraft {
  return {
    input_per_million: String(pricing.input_per_million),
    output_per_million: String(pricing.output_per_million),
    cache_read_per_million: String(pricing.cache_read_per_million),
    cache_write_per_million: String(pricing.cache_write_per_million),
  };
}

function formatPrice(value: number) {
  return `$${value}`;
}

function parsePrice(value: string, label: string) {
  const price = Number(value);
  if (!value.trim() || !Number.isFinite(price) || price < 0) {
    throw new Error(t("{label}必须是非负数", { label }));
  }
  return price;
}

function toSettings(draft: PricingDraft): TokenPricingSettings {
  return {
    input_per_million: parsePrice(draft.input_per_million, t("输入价格")),
    output_per_million: parsePrice(draft.output_per_million, t("输出价格")),
    cache_read_per_million: parsePrice(draft.cache_read_per_million, t("缓存读取价格")),
    cache_write_per_million: parsePrice(draft.cache_write_per_million, t("缓存写入价格")),
  };
}

export function PricingSettingsCard() {
  const { pricing } = useAppStore();
  const [draft, setDraft] = useState<PricingDraft>(() => toDraft(pricing));
  const [editing, setEditing] = useState(false);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    if (!editing) setDraft(toDraft(pricing));
  }, [pricing, editing]);

  const edit = () => {
    setDraft(toDraft(pricing));
    setEditing(true);
  };

  const cancel = () => {
    setDraft(toDraft(pricing));
    setEditing(false);
  };

  const save = async () => {
    try {
      setSaving(true);
      const next = toSettings(draft);
      if (await appStore.updatePricingSettings(next)) {
        setEditing(false);
        notify.success(t("定价设置已保存"));
      }
    } catch (cause) {
      notify.error(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setSaving(false);
    }
  };

  const restoreDefault = () => {
    setDraft(toDraft(DEFAULT_TOKEN_PRICING));
  };

  const action = editing ? (
    <div className="flex items-center gap-2">
      <Button variant="secondary" size="sm" disabled={saving} onClick={restoreDefault}>
        <RotateCcw className="h-3.5 w-3.5" />
        <span>{t("恢复默认")}</span>
      </Button>
      <Button variant="ghost" size="sm" disabled={saving} onClick={cancel}>
        {t("取消")}
      </Button>
      <Button
        variant="primary"
        size="sm"
        loading={saving}
        disabled={saving}
        onClick={() => void save()}
      >
        {saving ? t("保存中…") : t("保存")}
      </Button>
    </div>
  ) : (
    <Button variant="secondary" size="sm" onClick={edit}>
      <Pencil className="h-3.5 w-3.5" />
      <span>{t("编辑")}</span>
    </Button>
  );

  const displayItems = [
    { label: t("输入价格（$/1M）"), value: formatPrice(pricing.input_per_million) },
    { label: t("输出价格（$/1M）"), value: formatPrice(pricing.output_per_million) },
    { label: t("缓存读取价格（$/1M）"), value: formatPrice(pricing.cache_read_per_million) },
    { label: t("缓存写入价格（$/1M）"), value: formatPrice(pricing.cache_write_per_million) },
  ];

  return (
    <SectionCard
      icon={<CircleDollarSign className="h-4 w-4" />}
      title={t("Token 定价")}
      description={t("用于首页价值估算的 Token 单价，单位：美元 / 百万 Token。")}
      action={action}
    >
      {editing ? (
        <div className="grid gap-4 sm:grid-cols-2">
          <FormField label={t("输入价格（$/1M）")}>
            <Input
              mono
              type="number"
              min={0}
              step="any"
              disabled={saving}
              value={draft.input_per_million}
              onChange={(event) =>
                setDraft({ ...draft, input_per_million: event.target.value })
              }
            />
          </FormField>
          <FormField label={t("输出价格（$/1M）")}>
            <Input
              mono
              type="number"
              min={0}
              step="any"
              disabled={saving}
              value={draft.output_per_million}
              onChange={(event) =>
                setDraft({ ...draft, output_per_million: event.target.value })
              }
            />
          </FormField>
          <FormField label={t("缓存读取价格（$/1M）")}>
            <Input
              mono
              type="number"
              min={0}
              step="any"
              disabled={saving}
              value={draft.cache_read_per_million}
              onChange={(event) =>
                setDraft({ ...draft, cache_read_per_million: event.target.value })
              }
            />
          </FormField>
          <FormField label={t("缓存写入价格（$/1M）")}>
            <Input
              mono
              type="number"
              min={0}
              step="any"
              disabled={saving}
              value={draft.cache_write_per_million}
              onChange={(event) =>
                setDraft({ ...draft, cache_write_per_million: event.target.value })
              }
            />
          </FormField>
        </div>
      ) : (
        <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
          {displayItems.map((item) => (
            <div
              key={item.label}
              className="rounded-lg border border-border-subtle bg-muted/45 px-3.5 py-2.5"
            >
              <div className="truncate text-[11px] text-subtle">{item.label}</div>
              <div className="mt-1 font-mono text-base font-semibold text-primary tabular-nums">
                {item.value}
              </div>
            </div>
          ))}
        </div>
      )}
    </SectionCard>
  );
}
