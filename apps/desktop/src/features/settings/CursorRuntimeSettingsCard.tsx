import { useEffect, useState } from "react";
import { AlertCircle, RefreshCw } from "lucide-react";
import { Badge, BrandIcon, Button, SectionCard, Switch, notify } from "../../components/ui";
import { api, type CursorRuntimeSettings } from "../../shared/api";

function errorText(cause: unknown) {
  return cause instanceof Error ? cause.message : String(cause);
}

export function CursorRuntimeSettingsCard() {
  const [settings, setSettings] = useState<CursorRuntimeSettings | null>(null);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [loadVersion, setLoadVersion] = useState(0);

  useEffect(() => {
    let active = true;
    setError(null);
    void api
      .cursorRuntimeSettings()
      .then((next) => {
        if (active) setSettings(next);
      })
      .catch((cause: unknown) => {
        if (active) setError(errorText(cause));
      });
    return () => {
      active = false;
    };
  }, [loadVersion]);

  const toggle = async (local_loop_enabled: boolean) => {
    if (!settings || saving) return;
    const previous = settings;
    setSettings({ local_loop_enabled });
    try {
      setSaving(true);
      setError(null);
      const next = await api.setCursorRuntimeSettings({ local_loop_enabled });
      setSettings(next);
      notify.success(
        next.local_loop_enabled
          ? t("已开启原生本地循环（RunInference），请重载 Grok Build 窗口使其生效")
          : t("已切回经典网关循环（AgentService），请重载 Grok Build 窗口使其生效"),
      );
    } catch (cause) {
      setSettings(previous);
      const text = errorText(cause);
      setError(text);
      notify.error(text);
    } finally {
      setSaving(false);
    }
  };

  return (
    <SectionCard
      icon={<BrandIcon brand="cursor" size="sm" />}
      title={t("Grok Build 原生代理循环")}
      action={
        settings ? (
          <Badge variant={settings.local_loop_enabled ? "success" : "neutral"}>
            {settings.local_loop_enabled ? t("原生 RunInference") : t("经典 AgentService")}
          </Badge>
        ) : error ? (
          <Button
            variant="secondary"
            size="sm"
            onClick={() => setLoadVersion((current) => current + 1)}
          >
            <RefreshCw className="h-3.5 w-3.5" />
            <span>{t("重试")}</span>
          </Button>
        ) : null
      }
    >
      <div className="space-y-4">
        {error && (
          <div
            role="alert"
            className="flex items-start gap-2 rounded-lg border border-danger/30 bg-danger-soft px-3 py-2 text-xs text-danger"
          >
            <AlertCircle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
            <span className="min-w-0 break-words">{error}</span>
          </div>
        )}

        <div className="flex items-center justify-between gap-4">
          <div className="min-w-0 space-y-1">
            <div className="text-[13px] font-medium text-primary">
              {t("启用原生本地循环（RunInference）")}
            </div>
            <p className="text-xs text-subtle leading-relaxed">
              {t(
                "开启后，Grok Build 客户端本地代理引擎会直接组装官方最新提示词、模式、用户规则、技能与子代理，并经由 PrismGate 转发给 BYOK 模型，同时本地接管联网搜索、网页抓取与图片生成。切换后需在 Grok Build 中执行重载窗口生效。",
              )}
            </p>
          </div>
          <Switch
            ariaLabel={t("启用原生本地循环（RunInference）")}
            checked={settings?.local_loop_enabled ?? true}
            disabled={!settings || saving}
            onCheckedChange={(checked) => void toggle(checked)}
          />
        </div>
      </div>
    </SectionCard>
  );
}
