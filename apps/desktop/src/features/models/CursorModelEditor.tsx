import { useMemo, useRef, type ReactNode } from "react";
import {
  Code2,
  Link2,
  Plug,
  RefreshCw,
  SlidersHorizontal,
} from "lucide-react";
import type { ModelInput, ModelType, ProviderConnection } from "../../shared/api";
import { defaultCustomHeadersText } from "../../shared/utils/modelDefaults";
import {
  modelPresets,
  presetEndpoint,
  trimTrailingSlash,
  type ModelPreset,
} from "../../shared/utils/modelPresets";
import { cn } from "../../shared/lib/cn";
import {
  Badge,
  BrandIcon,
  Button,
  Combobox,
  FormField,
  Input,
  JsonEditor,
  ModelLogo,
  SecretInput,
  Select,
  Switch,
  Textarea,
  type ComboboxHandle,
  type ComboboxOption,
} from "../../components/ui";
import { CursorPresetChips } from "./CursorPresetChips";
import { parseHeadersJson, parseJsonObject } from "./ProviderConnectionsCard";

export type CursorModelDraft = {
  providerId: string;
  model: ModelInput;
  openAIExtraParamsText: string;
  customHeadersText: string;
  anthropicExtraParamsText: string;
};

export const emptyCursorModelDraft = (): CursorModelDraft => ({
  providerId: "builtin/openai",
  model: {
    sort_order: 0,
    display_name: "",
    group_name: null,
    provider_id: null,
    type: "openai",
    base_url: "",
    use_full_url: false,
    api_key: "",
    tooltip_data: "",
    model_id: "",
    reasoning_effort: null,
    openai_endpoint: "/v1/responses",
    openai_extra_params_enabled: false,
    openai_extra_params: {},
    custom_headers_enabled: false,
    custom_headers: {},
    anthropic_extra_params_enabled: false,
    anthropic_extra_params: {},
    context_window_tokens: null,
    max_completion_tokens: null,
    anthropic_max_tokens: null,
    anthropic_thinking_effort: "xhigh",
    thinking_budget_tokens: null,
  },
  openAIExtraParamsText: "{}",
  customHeadersText: defaultCustomHeadersText,
  anthropicExtraParamsText: "{}",
});

export function CursorModelEditor({
  draft,
  modelOptions,
  discovering,
  providers,
  disabled = false,
  onChange,
  onDiscover,
}: {
  draft: CursorModelDraft;
  modelOptions: string[];
  providers: ProviderConnection[];
  discovering: boolean;
  disabled?: boolean;
  onChange: (draft: CursorModelDraft) => void;
  onDiscover: () => Promise<boolean>;
}) {
  const modelCombobox = useRef<ComboboxHandle>(null);

  const setModel = (patch: Partial<ModelInput>) =>
    onChange({ ...draft, model: { ...draft.model, ...patch } });

  const applyProvider = (providerId: string) => {
    const provider = providers.find((item) => item.provider_id === providerId);
    if (!provider) {
      setModel({ provider_id: null });
      return;
    }
    onChange({
      ...draft,
      providerId: `builtin/${provider.type}`,
      model: {
        ...draft.model,
        provider_id: provider.provider_id,
        type: provider.type,
        base_url: provider.base_url,
        use_full_url: provider.use_full_url,
        api_key: provider.api_key,
        custom_headers_enabled: provider.custom_headers_enabled,
        custom_headers: { ...provider.custom_headers },
        openai_endpoint:
          provider.type === "openai"
            ? draft.model.openai_endpoint || "/v1/responses"
            : "",
        anthropic_thinking_effort:
          provider.type === "anthropic"
            ? draft.model.anthropic_thinking_effort || "xhigh"
            : null,
      },
      customHeadersText: JSON.stringify(provider.custom_headers, null, 2),
    });
  };

  const setType = (type: ModelType) => {
    if (type === draft.model.type) return;
    const other: ModelType = type === "anthropic" ? "openai" : "anthropic";
    const trimmedBaseUrl = trimTrailingSlash(draft.model.base_url.trim());
    const preset = modelPresets.find(
      (candidate) =>
        trimTrailingSlash(presetEndpoint(candidate, other).baseUrl) === trimmedBaseUrl,
    );
    const endpoint = preset ? presetEndpoint(preset, type) : null;
    onChange({
      ...draft,
      providerId: `builtin/${type}`,
      model: {
        ...draft.model,
        type,
        provider_id: null,
        ...(endpoint
          ? {
              base_url: endpoint.baseUrl,
              use_full_url: endpoint.useFullUrl,
              custom_headers_enabled: endpoint.customHeaders !== null,
              custom_headers: endpoint.customHeaders ? { ...endpoint.customHeaders } : {},
            }
          : {}),
        openai_endpoint:
          type === "openai"
            ? endpoint?.openaiEndpoint || draft.model.openai_endpoint || "/v1/responses"
            : "",
        anthropic_thinking_effort:
          type === "anthropic" ? draft.model.anthropic_thinking_effort || "xhigh" : null,
      },
      customHeadersText: endpoint?.customHeaders
        ? JSON.stringify(endpoint.customHeaders, null, 2)
        : draft.customHeadersText,
    });
  };

  const applyPreset = (preset: ModelPreset) => {
    const endpoint = presetEndpoint(preset, draft.model.type);
    const first = preset.models[0];
    const currentBase = trimTrailingSlash(draft.model.base_url.trim());
    const sameProvider = [preset.endpoints.anthropic, preset.endpoints.openai].some(
      (candidate) => trimTrailingSlash(candidate.baseUrl) === currentBase,
    );
    onChange({
      ...draft,
      model: {
        ...draft.model,
        provider_id: null,
        base_url: endpoint.baseUrl,
        use_full_url: endpoint.useFullUrl,
        openai_endpoint:
          draft.model.type === "openai"
            ? endpoint.openaiEndpoint
            : draft.model.openai_endpoint,
        custom_headers_enabled: endpoint.customHeaders !== null,
        custom_headers: endpoint.customHeaders ? { ...endpoint.customHeaders } : {},
        api_key: sameProvider ? draft.model.api_key : "",
        model_id: first?.model_id ?? draft.model.model_id,
        display_name: first?.display_name ?? draft.model.display_name,
        tooltip_data:
          !draft.model.tooltip_data.trim() || draft.model.tooltip_data === t("备注")
            ? preset.name
            : draft.model.tooltip_data,
        context_window_tokens:
          first?.context_window_tokens ?? draft.model.context_window_tokens,
        ...(draft.model.type === "openai"
          ? {
              max_completion_tokens:
                first?.max_output_tokens ?? draft.model.max_completion_tokens,
            }
          : {
              anthropic_max_tokens:
                first?.max_output_tokens ?? draft.model.anthropic_max_tokens,
            }),
      },
      customHeadersText: endpoint.customHeaders
        ? JSON.stringify(endpoint.customHeaders, null, 2)
        : draft.customHeadersText,
    });
  };

  const canDiscover = Boolean(draft.model.base_url.trim() && draft.model.api_key.trim());

  const combinedOptions = useMemo<ComboboxOption[]>(() => {
    const normalizedBase = trimTrailingSlash(draft.model.base_url.trim());
    const presetDescriptions = new Map<string, string>();
    const orderedIds: string[] = [];
    const seen = new Set<string>();

    for (const id of modelOptions) {
      if (!id || seen.has(id)) continue;
      seen.add(id);
      orderedIds.push(id);
    }

    for (const preset of modelPresets) {
      if (trimTrailingSlash(presetEndpoint(preset, draft.model.type).baseUrl) !== normalizedBase) {
        continue;
      }
      for (const item of preset.models) {
        presetDescriptions.set(item.model_id, `${preset.name} / ${item.display_name}`);
        if (!seen.has(item.model_id)) {
          seen.add(item.model_id);
          orderedIds.push(item.model_id);
        }
      }
    }

    return orderedIds.map((id) => ({
      value: id,
      description: presetDescriptions.get(id),
    }));
  }, [draft.model.base_url, draft.model.type, modelOptions]);

  const discoverModels = async () => {
    if (await onDiscover()) {
      modelCombobox.current?.openAll();
    }
  };

  const linkedProvider = draft.model.provider_id
    ? providers.find((item) => item.provider_id === draft.model.provider_id) ?? null
    : null;

  const connectionOptions = providers.map((provider) => ({
    value: provider.provider_id,
    label: provider.name,
    description: `${provider.type === "anthropic" ? "Anthropic" : "OpenAI"} (${t("{count} 个模型", { count: provider.model_count })})`,
  }));

  const requestUrlPlaceholder = draft.model.use_full_url
    ? draft.model.type === "anthropic"
      ? "https://api.anthropic.com/v1/messages"
      : draft.model.openai_endpoint === "/v1/chat/completions"
        ? "https://api.openai.com/v1/chat/completions"
        : "https://api.openai.com/v1/responses"
    : draft.model.type === "anthropic"
      ? "https://api.anthropic.com"
      : "https://api.openai.com";

  const customHeadersError = draft.model.custom_headers_enabled
    ? validateHeadersText(draft.customHeadersText)
    : null;
  const openAIExtraError =
    draft.model.type === "openai" && draft.model.openai_extra_params_enabled
      ? validateObjectText(draft.openAIExtraParamsText, t("OpenAI 额外参数"))
      : null;
  const anthropicExtraError =
    draft.model.type === "anthropic" && draft.model.anthropic_extra_params_enabled
      ? validateObjectText(draft.anthropicExtraParamsText, t("Anthropic 额外参数"))
      : null;

  return (
    <div className="space-y-5">
      <CursorPresetChips
        type={draft.model.type}
        baseUrl={draft.model.base_url}
        onPick={applyPreset}
      />

      <EditorSection
        title={t("连接配置")}
        description={t("选择已有供应商连接快速填充，或直接填写上游接口地址与密钥")}
        icon={<Plug className="h-3.5 w-3.5" />}
        badge={
          linkedProvider ? (
            <Badge variant="accent">
              <Link2 className="h-2.5 w-2.5" />
              <span>{linkedProvider.name}</span>
            </Badge>
          ) : undefined
        }
      >
        <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
          <FormField
            label={t("供应商连接")}
            hint={t("选择后自动填充协议类型、地址、API Key 和自定义 Headers。")}
          >
            <Select
              ariaLabel={t("供应商连接")}
              disabled={disabled}
              value={draft.model.provider_id ?? ""}
              options={[{ value: "", label: t("直接配置") }, ...connectionOptions]}
              onValueChange={applyProvider}
            />
          </FormField>

          <FormField
            label={t("协议类型")}
            hint={t("切换协议会自动解除供应商连接绑定并适配已知预设端点。")}
          >
            <div
              role="group"
              aria-label={t("协议类型")}
              className="grid h-9 grid-cols-2 gap-1 rounded-lg border border-border-default bg-muted p-1"
            >
              <button
                type="button"
                disabled={disabled}
                aria-pressed={draft.model.type === "openai"}
                onClick={() => setType("openai")}
                className={cn(
                  "inline-flex items-center justify-center gap-1.5 rounded-md text-xs font-medium transition-all outline-none",
                  draft.model.type === "openai"
                    ? "bg-surface text-accent shadow-[var(--shadow-sm)]"
                    : "text-secondary hover:text-primary",
                )}
              >
                <BrandIcon brand="openai" size="xs" />
                <span>OpenAI</span>
              </button>
              <button
                type="button"
                disabled={disabled}
                aria-pressed={draft.model.type === "anthropic"}
                onClick={() => setType("anthropic")}
                className={cn(
                  "inline-flex items-center justify-center gap-1.5 rounded-md text-xs font-medium transition-all outline-none",
                  draft.model.type === "anthropic"
                    ? "bg-surface text-warning shadow-[var(--shadow-sm)]"
                    : "text-secondary hover:text-primary",
                )}
              >
                <BrandIcon brand="anthropic" size="xs" />
                <span>Anthropic</span>
              </button>
            </div>
          </FormField>

          <FormField
            className="sm:col-span-2"
            label={draft.model.use_full_url ? t("完整请求 URL") : t("服务器地址")}
            required
            hint={
              draft.model.use_full_url
                ? t("系统会原样使用此地址，不追加或修改请求路径。")
                : t("填写根地址或以版本结尾的地址（如 /v1），系统按协议补全端点路径。")
            }
            action={
              <div className="flex items-center gap-2">
                <span className="text-[11px] text-secondary">{t("使用完整 URL")}</span>
                <Switch
                  size="sm"
                  checked={draft.model.use_full_url}
                  disabled={disabled}
                  ariaLabel={t("使用完整 URL")}
                  onCheckedChange={(use_full_url) => setModel({ use_full_url })}
                />
              </div>
            }
          >
            <Input
              mono
              disabled={disabled}
              placeholder={requestUrlPlaceholder}
              value={draft.model.base_url}
              onChange={(event) => setModel({ base_url: event.target.value })}
            />
          </FormField>

          <FormField
            className={draft.model.type === "openai" ? undefined : "sm:col-span-2"}
            label="API Key"
            required
            hint={t("访问模型服务所需的密钥。")}
          >
            <SecretInput
              placeholder="sk-xxxxxx"
              autoComplete="off"
              disabled={disabled}
              value={draft.model.api_key}
              onChange={(event) => setModel({ api_key: event.target.value })}
            />
          </FormField>

          {draft.model.type === "openai" && (
            <FormField
              label={t("请求协议")}
              hint={
                draft.model.use_full_url
                  ? t("切换协议会改变请求与响应格式，完整请求 URL 保持不变。")
                  : t("切换协议会改变请求与响应格式，并切换服务器地址下的请求端点。")
              }
            >
              <Select
                ariaLabel={t("请求协议")}
                disabled={disabled}
                value={draft.model.openai_endpoint}
                options={[
                  { value: "/v1/responses", label: "Responses API", description: "/v1/responses" },
                  {
                    value: "/v1/chat/completions",
                    label: "Chat Completions API",
                    description: "/v1/chat/completions",
                  },
                ]}
                onValueChange={(openai_endpoint) => setModel({ openai_endpoint })}
              />
            </FormField>
          )}
        </div>
      </EditorSection>

      <EditorSection
        title={t("模型信息")}
        description={t("配置发送给上游的模型标识以及 Grok Build 中展示的名称、分组和备注")}
        icon={
          <ModelLogo
            modelId={draft.model.model_id}
            displayName={draft.model.display_name}
            baseUrl={draft.model.base_url}
            type={draft.model.type}
            size="sm"
          />
        }
      >
        <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
          <FormField
            className="sm:col-span-2"
            label={t("模型名称")}
            required
            hint={t("可以直接输入模型标识，也可以点击右侧按钮读取接口返回的模型列表。")}
          >
            <div className="flex items-center gap-2">
              <Combobox
                ref={modelCombobox}
                mono
                disabled={disabled}
                ariaLabel={t("模型名称")}
                className="min-w-0 flex-1"
                value={draft.model.model_id}
                options={combinedOptions}
                placeholder={
                  draft.model.type === "anthropic" ? "claude-opus-4-6" : "gpt-5"
                }
                onChange={(model_id) =>
                  setModel({
                    model_id,
                    display_name: draft.model.display_name || model_id,
                  })
                }
              />
              <Button
                variant="default"
                size="md"
                loading={discovering}
                disabled={disabled || discovering || !canDiscover}
                onClick={() => void discoverModels()}
              >
                {!discovering && <RefreshCw className="h-3.5 w-3.5" />}
                <span>{discovering ? t("获取中") : t("获取模型列表")}</span>
              </Button>
            </div>
          </FormField>

          <FormField
            label={t("显示名称")}
            required
            hint={t("仅用于界面展示，不会改变发送给模型服务的模型名称。")}
          >
            <Input
              disabled={disabled}
              placeholder={t("例如：主力模型")}
              value={draft.model.display_name}
              onChange={(event) => setModel({ display_name: event.target.value })}
            />
          </FormField>

          <FormField
            label={t("分组名称")}
            hint={t("作为按供应商分组时的标题及 Grok Build 选择器徽章；留空按服务器域名显示。")}
          >
            <Input
              disabled={disabled}
              placeholder={t("留空使用服务器域名")}
              value={draft.model.group_name ?? ""}
              onChange={(event) =>
                setModel({ group_name: event.target.value ? event.target.value : null })
              }
            />
          </FormField>

          <FormField
            className="sm:col-span-2"
            label={t("备注")}
            required
            hint={t("显示在 Grok Build 模型说明中，支持 **加粗**、*斜体* 与换行；纯文本会自动按官方样式排版。")}
          >
            <Textarea
              rows={3}
              disabled={disabled}
              placeholder={t("请输入模型备注，支持 **加粗** 与 *斜体* 富文本")}
              value={draft.model.tooltip_data}
              onChange={(event) => setModel({ tooltip_data: event.target.value })}
            />
          </FormField>
        </div>
      </EditorSection>

      <EditorSection
        title={t("上下文与推理参数")}
        description={t("控制上下文窗口、最大输出 Token 及推理思考强度")}
        icon={<SlidersHorizontal className="h-3.5 w-3.5" />}
      >
        <div className="grid grid-cols-1 gap-4 sm:grid-cols-3">
          <FormField label={t("上下文窗口 Token")} hint={t("留空时使用默认值。")}>
            <Input
              type="number"
              min={1}
              step={1}
              mono
              disabled={disabled}
              placeholder={t("留空使用默认值")}
              value={draft.model.context_window_tokens ?? ""}
              onChange={(event) =>
                setModel({ context_window_tokens: numberValue(event.target.value) })
              }
            />
          </FormField>

          {draft.model.type === "openai" ? (
            <>
              <FormField label={t("最大输出 Token")} hint={t("留空时使用默认值。")}>
                <Input
                  type="number"
                  min={1}
                  step={1}
                  mono
                  disabled={disabled}
                  placeholder={t("留空使用默认值")}
                  value={draft.model.max_completion_tokens ?? ""}
                  onChange={(event) =>
                    setModel({ max_completion_tokens: numberValue(event.target.value) })
                  }
                />
              </FormField>
              <FormField label={t("推理强度")} hint={t("传递给支持的 OpenAI 推理模型。")}>
                <Select
                  ariaLabel={t("推理强度")}
                  disabled={disabled}
                  value={draft.model.reasoning_effort ?? ""}
                  options={effortOptions(true)}
                  onValueChange={(value) => setModel({ reasoning_effort: value || null })}
                />
              </FormField>
            </>
          ) : (
            <>
              <FormField label={t("最大输出 Token")} hint={t("留空时使用默认值。")}>
                <Input
                  type="number"
                  min={1}
                  step={1}
                  mono
                  disabled={disabled}
                  placeholder={t("留空使用默认值")}
                  value={draft.model.anthropic_max_tokens ?? ""}
                  onChange={(event) =>
                    setModel({ anthropic_max_tokens: numberValue(event.target.value) })
                  }
                />
              </FormField>
              <FormField label={t("思考等级")} hint={t("Anthropic 模型的思考输出等级。")}>
                <Select
                  ariaLabel={t("思考等级")}
                  disabled={disabled}
                  value={draft.model.anthropic_thinking_effort ?? "xhigh"}
                  options={effortOptions(false)}
                  onValueChange={(anthropic_thinking_effort) =>
                    setModel({ anthropic_thinking_effort })
                  }
                />
              </FormField>
              <FormField
                className="sm:col-span-3"
                label={t("思考预算 Token")}
                hint={t(
                  "此预算仅在模型支持固定思考预算，或启用 Anthropic 额外参数并设置 thinking.type=enabled 时适用。预算至少为 1024 Token，通常须小于最大输出 Token。额外参数中显式填写的预算优先。",
                )}
              >
                <Input
                  type="number"
                  min={1}
                  step={1}
                  mono
                  disabled={disabled}
                  placeholder={t("留空使用默认值")}
                  value={draft.model.thinking_budget_tokens ?? ""}
                  onChange={(event) =>
                    setModel({ thinking_budget_tokens: numberValue(event.target.value) })
                  }
                />
              </FormField>
            </>
          )}
        </div>
      </EditorSection>

      <EditorSection
        title={t("高级配置")}
        description={t("关闭对应开关时不会校验或发送草稿中的 JSON 内容")}
        icon={<Code2 className="h-3.5 w-3.5" />}
      >
        <div className="space-y-3">
          <ToggleJsonField
            label={t("自定义 Headers")}
            description={t("附加到上游请求的 HTTP 请求头，必须为字符串值 JSON 对象。")}
            enabled={draft.model.custom_headers_enabled}
            disabled={disabled}
            text={draft.customHeadersText}
            error={customHeadersError}
            onEnabledChange={(custom_headers_enabled) =>
              setModel({ custom_headers_enabled })
            }
            onTextChange={(customHeadersText) =>
              onChange({ ...draft, customHeadersText })
            }
          />
          {draft.model.type === "openai" ? (
            <ToggleJsonField
              label={t("OpenAI 额外参数")}
              description={t("合并到 OpenAI 请求体顶层的 JSON 对象参数。")}
              enabled={draft.model.openai_extra_params_enabled}
              disabled={disabled}
              text={draft.openAIExtraParamsText}
              error={openAIExtraError}
              onEnabledChange={(openai_extra_params_enabled) =>
                setModel({ openai_extra_params_enabled })
              }
              onTextChange={(openAIExtraParamsText) =>
                onChange({ ...draft, openAIExtraParamsText })
              }
            />
          ) : (
            <ToggleJsonField
              label={t("Anthropic 额外参数")}
              description={t("合并到 Anthropic 请求体顶层的 JSON 对象参数。")}
              enabled={draft.model.anthropic_extra_params_enabled}
              disabled={disabled}
              text={draft.anthropicExtraParamsText}
              error={anthropicExtraError}
              onEnabledChange={(anthropic_extra_params_enabled) =>
                setModel({ anthropic_extra_params_enabled })
              }
              onTextChange={(anthropicExtraParamsText) =>
                onChange({ ...draft, anthropicExtraParamsText })
              }
            />
          )}
        </div>
      </EditorSection>
    </div>
  );
}

function EditorSection({
  title,
  description,
  icon,
  badge,
  children,
}: {
  title: ReactNode;
  description?: ReactNode;
  icon: ReactNode;
  badge?: ReactNode;
  children: ReactNode;
}) {
  return (
    <section className="rounded-xl border border-border-subtle bg-surface/60">
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border-subtle px-4 py-3">
        <div className="flex min-w-0 items-center gap-2.5">
          <span className="flex h-6 w-6 shrink-0 items-center justify-center rounded-md bg-muted text-secondary">
            {icon}
          </span>
          <div className="min-w-0">
            <h3 className="text-xs font-semibold text-primary">{title}</h3>
            {description && (
              <p className="text-[11px] text-subtle">{description}</p>
            )}
          </div>
        </div>
        {badge}
      </div>
      <div className="p-4">{children}</div>
    </section>
  );
}

function ToggleJsonField({
  label,
  description,
  enabled,
  disabled,
  text,
  error,
  onEnabledChange,
  onTextChange,
}: {
  label: string;
  description: string;
  enabled: boolean;
  disabled: boolean;
  text: string;
  error: string | null;
  onEnabledChange: (enabled: boolean) => void;
  onTextChange: (text: string) => void;
}) {
  return (
    <div className="rounded-xl border border-border-default bg-muted/35 p-3.5">
      <div className="flex items-center justify-between gap-3">
        <div className="min-w-0">
          <div className="text-xs font-medium text-primary">{label}</div>
          <p className="mt-0.5 text-[11px] text-subtle">{description}</p>
        </div>
        <Switch
          size="sm"
          checked={enabled}
          disabled={disabled}
          ariaLabel={label}
          onCheckedChange={onEnabledChange}
        />
      </div>
      {enabled && (
        <div className="mt-3 space-y-1.5">
          <JsonEditor
            ariaLabel={label}
            height={176}
            readOnly={disabled}
            value={text}
            onChange={onTextChange}
          />
          {error && <p className="text-xs text-danger">{error}</p>}
        </div>
      )}
    </div>
  );
}

function numberValue(value: string): number | null {
  const trimmed = value.trim();
  if (!trimmed) return null;
  const parsed = Number(trimmed);
  return Number.isFinite(parsed) ? Math.trunc(parsed) : null;
}

function validateHeadersText(text: string): string | null {
  try {
    parseHeadersJson(text);
    return null;
  } catch (cause) {
    return cause instanceof Error ? cause.message : String(cause);
  }
}

function validateObjectText(text: string, label: string): string | null {
  try {
    parseJsonObject(text, label);
    return null;
  } catch (cause) {
    return cause instanceof Error ? cause.message : String(cause);
  }
}

function effortOptions(optional: boolean) {
  return [
    ...(optional ? [{ value: "", label: t("不设置") }] : []),
    { value: "low", label: "Low" },
    { value: "medium", label: "Medium" },
    { value: "high", label: "High" },
    { value: "xhigh", label: "Extra High" },
    { value: "max", label: "Max" },
  ];
}
