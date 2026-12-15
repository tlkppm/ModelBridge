import { useEffect, useState } from "react";
import { CircleDollarSign, Pencil, RefreshCw, RotateCcw } from "lucide-react";
import {
  Button,
  FormField,
  Input,
  SectionCard,
  notify,
} from "../../components/ui";
import { api, type OfficialPricingStatus, type TokenPricingSettings } from "../../shared/api";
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
  const [catalog, setCatalog] = useState<OfficialPricingStatus | null>(null);
  const [syncingCatalog, setSyncingCatalog] = useState(false);

  useEffect(() => {
    if (!editing) setDraft(toDraft(pricing));
  }, [pricing, editing]);

  useEffect(() => {
    let active = true;
    void api.pricingCatalog().then((status) => {
      if (active) setCatalog(status);
    }).catch(() => {});
    return () => {
      active = false;
    };
  }, []);

  const syncCatalog = async () => {
    try {
      setSyncingCatalog(true);
      const next = await api.syncOfficialPricing();
      setCatalog(next);
      await appStore.refresh();
      notify.success(t("已同步上游官方定价（{count} 个模型）", { count: next.model_count }));
    } catch (cause) {
      notify.error(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setSyncingCatalog(false);
    }
  };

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
    <div className="flex items-center gap-2">
      <Button
        variant="secondary"
        size="sm"
        loading={syncingCatalog}
        disabled={syncingCatalog}
        onClick={() => void syncCatalog()}
      >
        <RefreshCw className="h-3.5 w-3.5" />
        <span>{syncingCatalog ? t("同步中…") : t("同步官方定价")}</span>
      </Button>
      <Button variant="secondary" size="sm" onClick={edit}>
        <Pencil className="h-3.5 w-3.5" />
        <span>{t("编辑兜底单价")}</span>
      </Button>
    </div>
  );

  const displayItems = [
    { label: t("输入价格（$/1M）"), value: formatPrice(pricing.input_per_million) },
    { label: t("输出价格（$/1M）"), value: formatPrice(pricing.output_per_million) },
    { label: t("缓存读取价格（$/1M）"), value: formatPrice(pricing.cache_read_per_million) },
    { label: t("缓存写入价格（$/1M）"), value: formatPrice(pricing.cache_write_per_million) },
  ];

  const syncedTime = catalog?.synced_at_ms
    ? new Date(catalog.synced_at_ms).toLocaleString()
    : null;

  return (
    <SectionCard
      icon={<CircleDollarSign className="h-4 w-4" />}
      title={t("Token 定价")}
      description={t("优先匹配上游官方模型定价目录，未命中模型时回退到下方兜底单价（美元 / 百万 Token）。")}
      action={action}
    >
      <div className="mb-3 flex flex-wrap items-center justify-between gap-2 rounded-lg border border-border-subtle bg-muted/35 px-3.5 py-2 text-xs text-secondary">
        <span>
          {catalog && catalog.model_count > 0
            ? t("上游官方目录：{source} · 已同步 {count} 条模型定价", {
                source: catalog.source,
                count: catalog.model_count,
              })
            : t("尚未同步上游官方模型定价目录，点击右上角即可自动拉取。")}
        </span>
        {syncedTime ? (
          <span className="font-mono text-[11px] text-subtle">{syncedTime}</span>
        ) : null}
      </div>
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
