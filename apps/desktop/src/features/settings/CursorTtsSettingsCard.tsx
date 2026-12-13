import { useEffect, useState } from "react";
import { AlertCircle, Pencil, RefreshCw } from "lucide-react";
import {
  Badge,
  BrandIcon,
  Button,
  FormField,
  Input,
  SectionCard,
  notify,
} from "../../components/ui";
import { api, type CursorTtsSettings } from "../../shared/api";

function errorText(cause: unknown) {
  return cause instanceof Error ? cause.message : String(cause);
}

export function CursorTtsSettingsCard() {
  const [saved, setSaved] = useState<CursorTtsSettings | null>(null);
  const [draft, setDraft] = useState<CursorTtsSettings>({ service_url: "" });
  const [editing, setEditing] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [loadVersion, setLoadVersion] = useState(0);

  useEffect(() => {
    let active = true;
    setError(null);
    void api
      .cursorTtsSettings()
      .then((settings) => {
        if (!active) return;
        setSaved(settings);
        setDraft(settings);
      })
      .catch((cause: unknown) => {
        if (active) setError(errorText(cause));
      });
    return () => {
      active = false;
    };
  }, [loadVersion]);

  const edit = () => {
    if (!saved) return;
    setDraft(saved);
    setError(null);
    setEditing(true);
  };

  const cancel = () => {
    if (saved) setDraft(saved);
    setError(null);
    setEditing(false);
  };

  const save = async () => {
    if (!saved || saving) return;
    try {
      setSaving(true);
      setError(null);
      const next = await api.setCursorTtsSettings({
        service_url: draft.service_url.trim(),
      });
      setSaved(next);
      setDraft(next);
      setEditing(false);
      notify.success(t("Grok Build TTS 设置已保存"));
    } catch (cause) {
      const text = errorText(cause);
      setError(text);
      notify.error(text);
    } finally {
      setSaving(false);
    }
  };

  const action = editing ? (
    <div className="flex items-center gap-2">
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
    <Button
      variant="secondary"
      size="sm"
      disabled={!saved && !error}
      onClick={saved ? edit : () => setLoadVersion((current) => current + 1)}
    >
      {saved ? (
        <Pencil className="h-3.5 w-3.5" />
      ) : error ? (
        <RefreshCw className="h-3.5 w-3.5" />
      ) : null}
      <span>{saved ? t("编辑") : error ? t("重试") : t("加载中…")}</span>
    </Button>
  );

  return (
    <SectionCard
      icon={<BrandIcon brand="cursor" size="sm" />}
      title={t("Grok Build 语音试听")}
      action={action}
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

        {editing ? (
          <FormField
            label={t("本地 TTS 服务地址")}
            hint={t("填写本机 TTS HTTP 服务的基础地址，留空时继续使用 Grok Build 官方 TTS。")}
          >
            <Input
              mono
              value={draft.service_url}
              disabled={saving}
              autoComplete="off"
              spellCheck={false}
              placeholder="http://127.0.0.1:5000"
              onChange={(event) => setDraft({ service_url: event.target.value })}
            />
          </FormField>
        ) : (
          <div className="flex flex-col gap-2 sm:flex-row sm:items-center sm:justify-between">
            <div className="min-w-0 space-y-0.5">
              <div className="text-[13px] font-medium text-primary">{t("本地 TTS 服务")}</div>
              <p className="text-xs text-subtle leading-relaxed">
                {t("试听请求会发送到本机服务；未配置时使用 Grok Build 官方 TTS。")}
              </p>
            </div>
            {saved?.service_url ? (
              <code className="max-w-full truncate rounded-md border border-border-subtle bg-muted px-2.5 py-1 font-mono text-xs text-primary">
                {saved.service_url}
              </code>
            ) : (
              <Badge variant="neutral" size="sm">
                {t("未配置")}
              </Badge>
            )}
          </div>
        )}

        <p className="rounded-lg border border-border-subtle bg-muted/45 px-3 py-2 text-xs text-subtle leading-relaxed">
          {t("服务需要接收 /aiserver.v1.AiService/TextToSpeech，并返回 Grok Build 兼容的 protobuf 音频响应。")}
        </p>
      </div>
    </SectionCard>
  );
}
