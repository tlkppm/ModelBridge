import { useState } from "react";
import { Globe, Info, Link2, Pencil, Plus, Trash2 } from "lucide-react";
import {
  api,
  type ProviderConnection,
  type ProviderConnectionInput,
} from "../../shared/api";
import {
  Badge,
  BrandIcon,
  Button,
  ConfirmDialog,
  FormField,
  Input,
  JsonEditor,
  Modal,
  ModelLogo,
  SecretInput,
  SectionCard,
  Switch,
  Tooltip,
  notify,
} from "../../components/ui";
import { cn } from "../../shared/lib/cn";
import { GatewaySetup } from "./GatewaySetup";

const emptyInput = (): ProviderConnectionInput => ({
  name: "",
  type: "openai",
  base_url: "",
  use_full_url: false,
  api_key: "",
  custom_headers_enabled: false,
  custom_headers: {},
});

export function parseJsonObject(text: string, label: string): Record<string, unknown> {
  let parsed: unknown;
  try {
    parsed = JSON.parse(text.trim() || "{}");
  } catch {
    throw new Error(t("{label} 必须是有效 JSON", { label }));
  }
  if (!parsed || Array.isArray(parsed) || typeof parsed !== "object") {
    throw new Error(t("{label} 必须是 JSON 对象", { label }));
  }
  return parsed as Record<string, unknown>;
}

export function parseHeadersJson(text: string): Record<string, string> {
  const parsed = parseJsonObject(text, t("自定义 Headers"));
  if (Object.values(parsed).some((value) => typeof value !== "string")) {
    throw new Error(t("自定义 Headers 的值必须都是字符串"));
  }
  return parsed as Record<string, string>;
}

export function tryParseJsonObject(text: string): Record<string, unknown> | null {
  try {
    const parsed: unknown = JSON.parse(text.trim() || "{}");
    if (!parsed || Array.isArray(parsed) || typeof parsed !== "object") return null;
    return parsed as Record<string, unknown>;
  } catch {
    return null;
  }
}

export function tryParseHeadersJson(text: string): Record<string, string> | null {
  const parsed = tryParseJsonObject(text);
  if (!parsed || Object.values(parsed).some((value) => typeof value !== "string")) {
    return null;
  }
  return parsed as Record<string, string>;
}

export function ProviderConnectionsCard({
  providers,
  disabled,
  onChanged,
}: {
  providers: ProviderConnection[];
  disabled: boolean;
  onChanged: () => void | Promise<void>;
}) {
  const [open, setOpen] = useState(false);
  const [editing, setEditing] = useState<ProviderConnection | null>(null);
  const [draft, setDraft] = useState<ProviderConnectionInput>(emptyInput);
  const [headersText, setHeadersText] = useState("{}");
  const [headersError, setHeadersError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [deleting, setDeleting] = useState<ProviderConnection | null>(null);

  const openCreate = () => {
    setEditing(null);
    setDraft(emptyInput());
    setHeadersText("{}");
    setHeadersError(null);
    setOpen(true);
  };

  const openEdit = (provider: ProviderConnection) => {
    setEditing(provider);
    setDraft({
      name: provider.name,
      type: provider.type,
      base_url: provider.base_url,
      use_full_url: provider.use_full_url,
      api_key: provider.api_key,
      custom_headers_enabled: provider.custom_headers_enabled,
      custom_headers: { ...provider.custom_headers },
    });
    setHeadersText(JSON.stringify(provider.custom_headers, null, 2));
    setHeadersError(null);
    setOpen(true);
  };

  const closeModal = () => {
    if (busy) return;
    setOpen(false);
    setEditing(null);
    setHeadersError(null);
  };

  const save = async () => {
    const name = draft.name.trim();
    const baseUrl = draft.base_url.trim();
    const apiKey = draft.api_key.trim();

    if (!name) {
      notify.error(t("供应商名称不能为空"));
      return;
    }
    if (!baseUrl) {
      notify.error(t("服务器地址或完整请求 URL 不能为空"));
      return;
    }
    if (!apiKey) {
      notify.error(t("API Key 不能为空"));
      return;
    }

    let customHeaders: Record<string, string>;
    if (draft.custom_headers_enabled) {
      try {
        customHeaders = parseHeadersJson(headersText);
        setHeadersError(null);
      } catch (cause) {
        const error = errorText(cause);
        setHeadersError(error);
        notify.error(error);
        return;
      }
    } else {
      setHeadersError(null);
      customHeaders = tryParseHeadersJson(headersText) ?? draft.custom_headers;
    }

    const input: ProviderConnectionInput = {
      ...draft,
      name,
      base_url: baseUrl,
      api_key: apiKey,
      custom_headers: customHeaders,
    };

    try {
      setBusy(true);
      if (editing) {
        await api.updateProvider(editing.provider_id, input);
        notify.success(t("供应商连接已更新"));
      } else {
        await api.createProvider(input);
        notify.success(t("供应商连接已创建"));
      }
      setOpen(false);
      setEditing(null);
      setHeadersError(null);
      await onChanged();
    } catch (cause) {
      notify.error(errorText(cause));
    } finally {
      setBusy(false);
    }
  };

  const remove = async () => {
    if (!deleting) return;
    try {
      setBusy(true);
      await api.deleteProvider(deleting.provider_id);
      const removedName = deleting.name;
      setDeleting(null);
      notify.success(t("已删除供应商连接「{name}」", { name: removedName }));
      await onChanged();
    } catch (cause) {
      notify.error(errorText(cause));
    } finally {
      setBusy(false);
    }
  };

  const urlPlaceholder = draft.use_full_url
    ? draft.type === "anthropic"
      ? "https://api.anthropic.com/v1/messages"
      : "https://api.openai.com/v1/responses"
    : draft.type === "anthropic"
      ? "https://api.anthropic.com"
      : "https://api.openai.com";

  return (
    <>
      <SectionCard
        title={
          <span className="inline-flex items-center gap-2">
            <span>{t("供应商连接")}</span>
            <Badge variant="neutral">{providers.length}</Badge>
          </span>
        }
        description={t("复用接口地址、API Key 与自定义请求头，修改后将同步更新关联模型")}
        icon={<Link2 className="h-4 w-4" />}
        action={
          <div className="flex items-center gap-1">
            <GatewaySetup onChanged={onChanged} disabled={disabled || busy} />
            <Button variant="default" size="sm" disabled={disabled} onClick={openCreate}>
              <Plus className="h-3.5 w-3.5" />
              <span>{t("新增供应商")}</span>
            </Button>
          </div>
        }
        noPadding={providers.length > 0}
      >
        {providers.length === 0 ? (
          <div className="flex flex-wrap items-center justify-between gap-2 text-xs text-subtle">
            <span>{t("尚未配置供应商连接，可在上方新增以供多个模型共享凭据与请求头。")}</span>
          </div>
        ) : (
          <div className="divide-y divide-border-subtle">
            {providers.map((provider) => {
              const inUse = provider.model_count > 0;
              return (
                <div
                  key={provider.provider_id}
                  className="flex flex-wrap items-center justify-between gap-3 px-5 py-3.5 transition-colors hover:bg-hover/40"
                >
                  <div className="flex min-w-0 flex-1 items-center gap-3">
                    <ModelLogo
                      baseUrl={provider.base_url}
                      displayName={provider.name}
                      type={provider.type}
                      size="sm"
                      framed
                    />
                    <div className="min-w-0 flex-1 space-y-1">
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="truncate text-[14px] font-semibold text-primary">
                          {provider.name}
                        </span>
                        <Badge variant={provider.type === "anthropic" ? "warning" : "accent"}>
                          <BrandIcon
                            brand={provider.type === "anthropic" ? "anthropic" : "openai"}
                            size="xs"
                          />
                          <span>{provider.type === "anthropic" ? "Anthropic" : "OpenAI"}</span>
                        </Badge>
                        <Badge variant={inUse ? "success" : "neutral"}>
                          {t("{count} 个模型", { count: provider.model_count })}
                        </Badge>
                        {provider.use_full_url && (
                          <Badge variant="outline">{t("完整 URL")}</Badge>
                        )}
                        {provider.custom_headers_enabled && (
                          <Badge variant="outline">{t("自定义 Headers")}</Badge>
                        )}
                      </div>
                      <Tooltip content={provider.base_url} align="start">
                        <div className="inline-flex max-w-full items-center gap-1.5 text-xs text-secondary">
                          <Globe className="h-3.5 w-3.5 shrink-0 text-subtle" />
                          <span className="truncate font-mono">{provider.base_url}</span>
                        </div>
                      </Tooltip>
                    </div>
                  </div>

                  <div className="flex shrink-0 items-center gap-1.5">
                    <Button
                      variant="ghost"
                      size="xs"
                      disabled={disabled || busy}
                      onClick={() => openEdit(provider)}
                    >
                      <Pencil className="h-3.5 w-3.5" />
                      <span>{t("编辑")}</span>
                    </Button>
                    <Tooltip
                      content={
                        inUse
                          ? t("仍有 {count} 个模型正在使用该连接，无法删除", {
                              count: provider.model_count,
                            })
                          : t("删除供应商")
                      }
                    >
                      <span className="inline-flex">
                        <Button
                          variant="danger-ghost"
                          size="xs"
                          disabled={disabled || busy || inUse}
                          onClick={() => setDeleting(provider)}
                        >
                          <Trash2 className="h-3.5 w-3.5" />
                          <span>{t("删除")}</span>
                        </Button>
                      </span>
                    </Tooltip>
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </SectionCard>

      <Modal
        open={open}
        onOpenChange={(next) => {
          if (!next) closeModal();
        }}
        title={editing ? t("编辑供应商") : t("新增供应商")}
        description={t("配置可复用的上游连接参数。")}
        size="lg"
        preventClose={busy}
        footer={
          <>
            <Button variant="ghost" size="sm" disabled={busy} onClick={closeModal}>
              {t("取消")}
            </Button>
            <Button variant="primary" size="sm" loading={busy} onClick={() => void save()}>
              {t("保存")}
            </Button>
          </>
        }
      >
        <div className="space-y-4">
          {editing && editing.model_count > 0 && (
            <div className="flex items-start gap-2 rounded-xl border border-accent/25 bg-accent-soft/50 px-3.5 py-2.5 text-xs text-primary">
              <Info className="mt-0.5 h-3.5 w-3.5 shrink-0 text-accent" />
              <span>
                {t("保存后将同步更新关联的 {count} 个模型的协议类型、地址、密钥和自定义 Headers。", {
                  count: editing.model_count,
                })}
              </span>
            </div>
          )}

          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
            <FormField label={t("供应商名称")} required>
              <Input
                placeholder={t("例如：主力 OpenAI 网关")}
                value={draft.name}
                disabled={busy}
                onChange={(event) => setDraft({ ...draft, name: event.target.value })}
              />
            </FormField>
            <FormField label={t("协议类型")} required>
              <div
                role="group"
                aria-label={t("协议类型")}
                className="grid h-9 grid-cols-2 gap-1 rounded-lg border border-border-default bg-muted p-1"
              >
                <button
                  type="button"
                  disabled={busy}
                  aria-pressed={draft.type === "openai"}
                  onClick={() => setDraft({ ...draft, type: "openai" })}
                  className={cn(
                    "inline-flex items-center justify-center gap-1.5 rounded-md text-xs font-medium transition-all outline-none",
                    draft.type === "openai"
                      ? "bg-surface text-accent shadow-[var(--shadow-sm)]"
                      : "text-secondary hover:text-primary",
                  )}
                >
                  <BrandIcon brand="openai" size="xs" />
                  <span>OpenAI</span>
                </button>
                <button
                  type="button"
                  disabled={busy}
                  aria-pressed={draft.type === "anthropic"}
                  onClick={() => setDraft({ ...draft, type: "anthropic" })}
                  className={cn(
                    "inline-flex items-center justify-center gap-1.5 rounded-md text-xs font-medium transition-all outline-none",
                    draft.type === "anthropic"
                      ? "bg-surface text-warning shadow-[var(--shadow-sm)]"
                      : "text-secondary hover:text-primary",
                  )}
                >
                  <BrandIcon brand="anthropic" size="xs" />
                  <span>Anthropic</span>
                </button>
              </div>
            </FormField>
          </div>

          <FormField
            label={draft.use_full_url ? t("完整请求 URL") : t("服务器地址")}
            required
            hint={
              draft.use_full_url
                ? t("系统会原样使用此地址，不追加或修改请求路径。")
                : t("填写根地址或以版本结尾的地址（如 /v1），系统按协议自动补全端点路径。")
            }
            action={
              <div className="flex items-center gap-2">
                <span className="text-[11px] text-secondary">{t("使用完整 URL")}</span>
                <Switch
                  size="sm"
                  checked={draft.use_full_url}
                  disabled={busy}
                  ariaLabel={t("使用完整 URL")}
                  onCheckedChange={(use_full_url) => setDraft({ ...draft, use_full_url })}
                />
              </div>
            }
          >
            <Input
              mono
              placeholder={urlPlaceholder}
              value={draft.base_url}
              disabled={busy}
              onChange={(event) => setDraft({ ...draft, base_url: event.target.value })}
            />
          </FormField>

          <FormField label="API Key" required hint={t("访问模型服务所需的密钥。")}>
            <SecretInput
              autoComplete="off"
              placeholder="sk-xxxxxx"
              value={draft.api_key}
              disabled={busy}
              onChange={(event) => setDraft({ ...draft, api_key: event.target.value })}
            />
          </FormField>

          <div className="rounded-xl border border-border-default bg-surface/70 p-3.5">
            <div className="flex items-center justify-between gap-3">
              <div className="min-w-0">
                <div className="text-xs font-medium text-primary">{t("自定义 Headers")}</div>
                <p className="mt-0.5 text-[11px] text-subtle">
                  {t("开启后附加自定义 HTTP 请求头，JSON 必须为纯对象且所有值为字符串。")}
                </p>
              </div>
              <Switch
                size="sm"
                checked={draft.custom_headers_enabled}
                disabled={busy}
                ariaLabel={t("启用自定义 Headers")}
                onCheckedChange={(custom_headers_enabled) => {
                  setDraft({ ...draft, custom_headers_enabled });
                  if (!custom_headers_enabled) setHeadersError(null);
                }}
              />
            </div>
            {draft.custom_headers_enabled && (
              <div className="mt-3 space-y-1.5">
                <JsonEditor
                  ariaLabel={t("自定义 Headers")}
                  height={176}
                  readOnly={busy}
                  value={headersText}
                  onChange={(next) => {
                    setHeadersText(next);
                    if (headersError) setHeadersError(null);
                  }}
                />
                {headersError && <p className="text-xs text-danger">{headersError}</p>}
              </div>
            )}
          </div>
        </div>
      </Modal>

      <ConfirmDialog
        open={deleting !== null}
        title={t("删除供应商")}
        variant="danger"
        busy={busy}
        cancelLabel={t("取消")}
        confirmLabel={t("删除")}
        onCancel={() => {
          if (!busy) setDeleting(null);
        }}
        onConfirm={() => void remove()}
      >
        <p className="text-xs leading-relaxed text-secondary">
          {deleting
            ? t("确定删除供应商连接「{name}」吗？删除后无法恢复。", { name: deleting.name })
            : t("供应商仍被模型使用时无法删除。")}
        </p>
      </ConfirmDialog>
    </>
  );
}

function errorText(cause: unknown) {
  return cause instanceof Error ? cause.message : String(cause);
}
