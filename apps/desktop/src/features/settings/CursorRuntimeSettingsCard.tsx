import { useEffect, useState } from "react";
import { AlertCircle, RefreshCw } from "lucide-react";
import { Badge, BrandIcon, Button, SectionCard, Switch, notify } from "../../components/ui";
import { api, type CursorRuntimeSettings } from "../../shared/api";

function errorText(cause: unknown) {
  return cause instanceof Error ? cause.message : String(cause);
}

function parseSettings(value: Partial<CursorRuntimeSettings> | null): CursorRuntimeSettings {
  const { local_loop_enabled, native_presentation = true } = value ?? {};
  if (typeof local_loop_enabled !== "boolean" || typeof native_presentation !== "boolean") {
    throw new Error(t("Grok Build 运行设置格式无效。"));
  }
  return { local_loop_enabled, native_presentation };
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
        if (active) setSettings(parseSettings(next));
      })
      .catch((cause: unknown) => {
        if (active) setError(errorText(cause));
      });
    return () => {
      active = false;
    };
  }, [loadVersion]);

  const toggle = async (key: keyof CursorRuntimeSettings, checked: boolean) => {
    if (!settings || saving) return;
    const next = { ...settings, [key]: checked };
    setSettings(next);
    try {
      setSaving(true);
      setError(null);
      const saved = parseSettings(await api.setCursorRuntimeSettings(next));
      if (
        saved.local_loop_enabled !== next.local_loop_enabled ||
        saved.native_presentation !== next.native_presentation
      ) {
        throw new Error(t("未能保存 Grok Build 运行设置，请重试。"));
      }
      notify.success(t("设置已保存，请完全重启 Grok Build 使其生效。"));
    } catch (cause) {
      setSettings(settings);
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
                "开启后，Grok Build 客户端本地代理引擎会直接组装官方最新提示词、模式、用户规则、技能与子代理，并经由 PrismGate 转发给 BYOK 模型，同时本地接管联网搜索、网页抓取与图片生成。",
              )}
            </p>
          </div>
          <Switch
            ariaLabel={t("启用原生本地循环（RunInference）")}
            checked={settings?.local_loop_enabled ?? true}
            disabled={!settings || saving}
            onCheckedChange={(checked) => void toggle("local_loop_enabled", checked)}
          />
        </div>

        {settings?.local_loop_enabled && (
          <div className="flex items-center justify-between gap-4 border-t border-border-subtle pt-4">
            <div className="min-w-0 space-y-1">
              <div className="text-[13px] font-medium text-primary">
                {t("由 Grok Build 原生展示")}
              </div>
              <p className="text-xs text-subtle leading-relaxed">
                {t(
                  "开启后，Grok Build 自行展示消息、图片和工具卡片。PrismGate 不对客户端脚本和界面应用补丁，不改写工具说明或历史结果，也不自动插入图片 Markdown。关闭后恢复额外的正文预览、用量显示和关于页增强。",
                )}
              </p>
            </div>
            <Switch
              ariaLabel={t("由 Grok Build 原生展示")}
              checked={settings.native_presentation}
              disabled={saving}
              onCheckedChange={(checked) => void toggle("native_presentation", checked)}
            />
          </div>
        )}

        <p className="text-xs text-subtle leading-relaxed">
          {t("修改以上设置后，需完全重启 Grok Build 才能生效。")}
        </p>
      </div>
    </SectionCard>
  );
}
