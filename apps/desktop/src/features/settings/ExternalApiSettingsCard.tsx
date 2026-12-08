import { useEffect, useRef, useState } from "react";
import { Check, Copy, KeyRound } from "lucide-react";
import {
  Badge,
  Button,
  FormField,
  SecretInput,
  SectionCard,
  Switch,
  notify,
} from "../../components/ui";
import { api, type ExternalApiSettings } from "../../shared/api";

function errorText(cause: unknown) {
  return cause instanceof Error ? cause.message : String(cause);
}

async function copyText(text: string) {
  try {
    await api.copyCursorText(text);
    return;
  } catch (cause) {
    if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(text);
      return;
    }
    throw cause;
  }
}

export function ExternalApiSettingsCard({ servicePort }: { servicePort: number }) {
  const [saved, setSaved] = useState<ExternalApiSettings | null>(null);
  const [draft, setDraft] = useState<ExternalApiSettings>({ enabled: false, api_key: "" });
  const [saving, setSaving] = useState(false);
  const [copied, setCopied] = useState(false);
  const copyTimerRef = useRef<number | null>(null);

  useEffect(() => {
    let active = true;
    void api
      .externalApiSettings()
      .then((settings) => {
        if (!active) return;
        setSaved(settings);
        setDraft(settings);
      })
      .catch((cause: unknown) => {
        if (active) notify.error(errorText(cause));
      });
    return () => {
      active = false;
      if (copyTimerRef.current !== null) window.clearTimeout(copyTimerRef.current);
    };
  }, []);

  const save = async () => {
    try {
      setSaving(true);
      const settings = await api.setExternalApiSettings(draft);
      setSaved(settings);
      setDraft(settings);
      notify.success(t("外部 API 设置已保存"));
    } catch (cause) {
      notify.error(errorText(cause));
    } finally {
      setSaving(false);
    }
  };

  const address = `http://127.0.0.1:${servicePort}/byok/v1`;
  const changed = Boolean(
    saved && (saved.enabled !== draft.enabled || saved.api_key !== draft.api_key),
  );

  const copyAddress = async () => {
    try {
      await copyText(address);
      setCopied(true);
      notify.success(t("已复制"));
      if (copyTimerRef.current !== null) window.clearTimeout(copyTimerRef.current);
      copyTimerRef.current = window.setTimeout(() => {
        setCopied(false);
        copyTimerRef.current = null;
      }, 1_500);
    } catch (cause) {
      notify.error(errorText(cause));
    }
  };

  return (
    <SectionCard
      icon={<KeyRound className="h-4 w-4" />}
      title={
        <span className="inline-flex items-center gap-2">
          <span>{t("外部 API")}</span>
          {saved && (
            <Badge variant={saved.enabled ? "success" : "neutral"} size="sm">
              {saved.enabled ? t("已启用") : t("未启用")}
            </Badge>
          )}
        </span>
      }
      action={
        <Button
          size="sm"
          variant="primary"
          loading={saving}
          disabled={!changed || saving}
          onClick={() => void save()}
        >
          {saving ? t("保存中…") : t("保存")}
        </Button>
      }
    >
      <div className="space-y-4">
        <div className="flex items-center justify-between gap-4">
          <div className="min-w-0 space-y-0.5">
            <div className="text-[13px] font-medium text-primary">{t("开启外部 API")}</div>
            <p className="text-xs text-subtle leading-relaxed">
              {t("允许本机应用使用密钥调用已配置的模型，包括插件模型。")}
            </p>
          </div>
          <Switch
            ariaLabel={t("开启外部 API")}
            checked={draft.enabled}
            disabled={!saved || saving}
            onCheckedChange={(enabled) => setDraft((current) => ({ ...current, enabled }))}
          />
        </div>

        <FormField
          label={t("API 密钥")}
          hint={t("开启后，所有外部请求都必须提供此密钥。")}
        >
          <SecretInput
            value={draft.api_key}
            autoComplete="off"
            spellCheck={false}
            disabled={!saved || saving}
            onChange={(event) =>
              setDraft((current) => ({ ...current, api_key: event.target.value }))
            }
          />
        </FormField>

        <div className="flex flex-col gap-2 rounded-lg border border-border-subtle bg-muted/60 px-3.5 py-2.5 sm:flex-row sm:items-center sm:justify-between">
          <div className="min-w-0 space-y-0.5">
            <div className="text-[11px] font-medium text-subtle">{t("基础地址")}</div>
            <code className="block break-all font-mono text-xs text-primary select-all">
              {address}
            </code>
          </div>
          <Button
            variant="secondary"
            size="xs"
            onClick={() => void copyAddress()}
            className="self-start sm:self-center"
          >
            {copied ? <Check className="h-3.5 w-3.5 text-success" /> : <Copy className="h-3.5 w-3.5" />}
            <span>{copied ? t("已复制") : t("复制")}</span>
          </Button>
        </div>
      </div>
    </SectionCard>
  );
}
