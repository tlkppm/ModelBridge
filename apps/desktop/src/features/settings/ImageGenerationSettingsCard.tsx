import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  AlertCircle,
  AlertTriangle,
  Image as ImageIcon,
  Pencil,
  RefreshCw,
  Search,
} from "lucide-react";
import {
  Badge,
  Button,
  Checkbox,
  Combobox,
  FormField,
  Input,
  ModelSelect,
  SecretInput,
  SectionCard,
  Select,
  Switch,
  notify,
  type ComboboxHandle,
  type ModelSelectOption,
} from "../../components/ui";
import {
  api,
  type ImageGenerationKeyAction,
  type ImageGenerationMode,
  type ImageGenerationSettingsInput,
  type ImageGenerationSettingsView,
} from "../../shared/api";
import { useAppStore } from "../../shared/store/appStore";
import { modelProviderName } from "../../shared/utils/modelProvider";

type ImageGenerationDraft = ImageGenerationSettingsInput & {
  key_action: ImageGenerationKeyAction;
  api_key: string;
};

function settingsDraft(view?: ImageGenerationSettingsView): ImageGenerationDraft {
  return {
    enabled: view?.enabled ?? false,
    mode: view?.mode ?? "existing",
    connection_model_hash: view?.connection_model_hash ?? "",
    base_url: view?.base_url ?? "",
    use_full_url: view?.use_full_url ?? false,
    image_model: view?.image_model ?? "",
    key_action: "keep",
    api_key: "",
  };
}

function urlOrigin(value: string) {
  try {
    return new URL(value.trim()).origin;
  } catch {
    return null;
  }
}

function errorText(cause: unknown) {
  return cause instanceof Error ? cause.message : String(cause);
}

export function ImageGenerationSettingsCard() {
  const { models } = useAppStore();
  const [saved, setSaved] = useState<ImageGenerationSettingsView | null>(null);
  const [draft, setDraft] = useState<ImageGenerationDraft>(() => settingsDraft());
  const [editing, setEditing] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [loadVersion, setLoadVersion] = useState(0);
  const [modelOptions, setModelOptions] = useState<string[]>([]);
  const [discovering, setDiscovering] = useState(false);
  const [discoveryError, setDiscoveryError] = useState<string | null>(null);
  const [discovered, setDiscovered] = useState(false);
  const discoveryVersion = useRef(0);
  const modelCombobox = useRef<ComboboxHandle>(null);

  const connection = models.find(
    (model) => model.type === "openai" && model.model_hash === draft.connection_model_hash,
  );

  const clearDiscovery = useCallback(() => {
    discoveryVersion.current += 1;
    setModelOptions([]);
    setDiscoveryError(null);
    setDiscovered(false);
    setDiscovering(false);
  }, []);

  useEffect(() => {
    let active = true;
    setError(null);
    void api
      .imageGenerationSettings()
      .then((view) => {
        if (!active) return;
        setSaved(view);
        setDraft(settingsDraft(view));
      })
      .catch((cause: unknown) => {
        if (active) setError(errorText(cause));
      });
    return () => {
      active = false;
      discoveryVersion.current += 1;
    };
  }, [loadVersion]);

  useEffect(clearDiscovery, [connection, clearDiscovery]);

  const changeConnection = (patch: Partial<ImageGenerationDraft>) => {
    clearDiscovery();
    setError(null);
    setDraft((current) => ({ ...current, ...patch }));
  };

  const savedOrigin = urlOrigin(saved?.base_url ?? "");
  const draftOrigin = urlOrigin(draft.base_url);
  const crossOrigin =
    draft.mode === "independent" &&
    Boolean(saved?.has_api_key) &&
    savedOrigin !== null &&
    draftOrigin !== null &&
    savedOrigin !== draftOrigin;
  const connectionError =
    draft.mode === "existing" && draft.connection_model_hash && !connection
      ? t("所选连接已失效或不是 OpenAI 兼容内置连接，请重新选择。")
      : null;

  const requestInput = (): ImageGenerationSettingsInput => {
    if (draft.mode === "independent") {
      if (draft.key_action === "replace" && !draft.api_key.trim()) {
        throw new Error(t("替换密钥时请输入非空 API 密钥。"));
      }
      if (crossOrigin && draft.key_action === "keep") {
        throw new Error(t("独立地址已跨源变更，必须替换密钥或显式清空，不能保留旧密钥。"));
      }
    }
    return {
      enabled: draft.enabled,
      mode: draft.mode,
      connection_model_hash: draft.connection_model_hash,
      base_url: draft.base_url.trim(),
      use_full_url: draft.use_full_url,
      image_model: draft.image_model.trim(),
      key_action: draft.mode === "existing" ? "keep" : draft.key_action,
      ...(draft.mode === "independent" && draft.key_action === "replace"
        ? { api_key: draft.api_key.trim() }
        : {}),
    };
  };

  const edit = () => {
    if (!saved) return;
    clearDiscovery();
    setDraft(settingsDraft(saved));
    setError(null);
    setEditing(true);
  };

  const cancel = () => {
    clearDiscovery();
    setDraft(settingsDraft(saved ?? undefined));
    setError(null);
    setEditing(false);
  };

  const save = async () => {
    if (!saved || saving) return;
    clearDiscovery();
    setSaving(true);
    setError(null);
    try {
      const view = await api.setImageGenerationSettings(requestInput());
      setSaved(view);
      setDraft(settingsDraft(view));
      setEditing(false);
      notify.success(t("图片生成设置已保存"));
    } catch (cause) {
      setError(errorText(cause));
    } finally {
      setDraft((current) => ({ ...current, api_key: "" }));
      setSaving(false);
    }
  };

  const discover = async () => {
    if (!editing || saving || discovering) return;
    const version = ++discoveryVersion.current;
    setDiscovering(true);
    setDiscoveryError(null);
    setModelOptions([]);
    setDiscovered(false);
    try {
      const result = await api.discoverImageModels(requestInput());
      if (version !== discoveryVersion.current) return;
      const options = [...new Set(result.models.filter((model) => model.trim()))];
      setModelOptions(options);
      setDiscovered(true);
      if (options.length) modelCombobox.current?.openAll();
    } catch (cause) {
      if (version === discoveryVersion.current) setDiscoveryError(errorText(cause));
    } finally {
      if (version === discoveryVersion.current) setDiscovering(false);
    }
  };

  const connectionOptions = useMemo<ModelSelectOption[]>(
    () =>
      models
        .filter((model) => model.type === "openai")
        .map((model) => ({
          value: model.model_hash,
          label:
            model.display_name && model.display_name !== model.model_id
              ? `${model.display_name} (${model.model_id})`
              : model.display_name || model.model_id,
          description: model.model_id,
          group: modelProviderName(model),
          modelId: model.model_id,
          baseUrl: model.base_url,
          type: model.type,
        })),
    [models],
  );

  const comboboxOptions = useMemo(
    () => modelOptions.map((item) => ({ value: item })),
    [modelOptions],
  );

  const canDiscover =
    draft.mode === "existing" ? Boolean(connection) : Boolean(draft.base_url.trim());
  const modeLabel = (mode: ImageGenerationMode) =>
    mode === "existing" ? t("已有连接") : t("独立 API");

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
      icon={<ImageIcon className="h-4 w-4" />}
      title={
        <span className="inline-flex items-center gap-2">
          <span>{t("图片生成")}</span>
          {saved && (
            <Badge variant={saved.enabled ? "success" : "neutral"} size="sm">
              {saved.enabled ? t("已启用") : t("未启用")}
            </Badge>
          )}
        </span>
      }
      action={action}
    >
      <div className="space-y-4">
        <div className="flex items-center justify-between gap-4">
          <div className="min-w-0 space-y-0.5">
            <div className="text-[13px] font-medium text-primary">{t("启用图片生成")}</div>
            <p className="text-xs text-subtle leading-relaxed">
              {t("保存后供 Grok Build 图片生成工具使用。切换开关不会发起网络请求。")}
            </p>
          </div>
          <Switch
            ariaLabel={t("启用图片生成")}
            checked={draft.enabled}
            disabled={!editing || saving}
            onCheckedChange={(enabled) =>
              setDraft((current) => ({ ...current, enabled }))
            }
          />
        </div>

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
          <div className="space-y-4">
            <FormField label={t("连接方式")}>
              <Select
                ariaLabel={t("连接方式")}
                value={draft.mode}
                disabled={saving}
                options={[
                  { value: "existing", label: t("已有连接") },
                  { value: "independent", label: t("独立 API") },
                ]}
                onValueChange={(mode) =>
                  changeConnection({
                    mode: mode as ImageGenerationMode,
                    key_action: "keep",
                    api_key: "",
                  })
                }
              />
            </FormField>

            {draft.mode === "existing" ? (
              <div className="space-y-3 rounded-lg border border-border-subtle bg-muted/45 p-4">
                <FormField
                  label={t("已有连接")}
                  hint={t("仅借用连接的地址、密钥和自定义 Headers，不修改聊天模型标识。插件连接不受支持。")}
                >
                  <ModelSelect
                    ariaLabel={t("已有连接")}
                    value={draft.connection_model_hash}
                    options={connectionOptions}
                    emptyOptionLabel={t("请选择已有连接")}
                    disabled={saving}
                    onChange={(connection_model_hash) =>
                      changeConnection({ connection_model_hash })
                    }
                  />
                </FormField>
                {connectionError && (
                  <div
                    role="alert"
                    className="flex items-start gap-2 rounded-lg border border-danger/30 bg-danger-soft px-3 py-2 text-xs text-danger"
                  >
                    <AlertCircle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                    <span className="min-w-0 break-words">{connectionError}</span>
                  </div>
                )}
                {!models.some((model) => model.type === "openai") && (
                  <p className="text-xs text-subtle">
                    {t("暂无 OpenAI 兼容内置连接，请先添加连接或改用独立 API。")}
                  </p>
                )}
              </div>
            ) : (
              <div className="space-y-4 rounded-lg border border-border-subtle bg-muted/45 p-4">
                <FormField
                  label={draft.use_full_url ? t("完整生图请求 URL") : t("独立 API 地址")}
                  hint={
                    draft.use_full_url
                      ? t("独立完整 URL 将原样用于生图请求，不追加路径。")
                      : t("独立地址将自动拼接图片生成端点，已有版本路径不会重复添加。")
                  }
                >
                  <Input
                    mono
                    value={draft.base_url}
                    disabled={saving}
                    autoComplete="off"
                    spellCheck={false}
                    placeholder={
                      draft.use_full_url
                        ? "https://api.example.com/v1/images/generations"
                        : "https://api.example.com"
                    }
                    onChange={(event) => changeConnection({ base_url: event.target.value })}
                  />
                </FormField>

                <Checkbox
                  label={t("使用完整请求地址")}
                  checked={draft.use_full_url}
                  disabled={saving}
                  onCheckedChange={(use_full_url) => changeConnection({ use_full_url })}
                />

                <div className="flex items-center justify-between gap-4 border-t border-border-subtle pt-3">
                  <span className="text-xs font-medium text-secondary">
                    {t("已保存的独立密钥")}
                  </span>
                  <Badge variant={saved?.has_api_key ? "success" : "neutral"} size="sm">
                    {saved?.has_api_key ? t("已设置") : t("未设置")}
                  </Badge>
                </div>

                <FormField
                  label={t("密钥操作")}
                  hint={t("不会回显已保存密钥。空输入不代表清空；保存或取消后清除密钥草稿，保存失败时需重新输入。")}
                >
                  <Select
                    ariaLabel={t("密钥操作")}
                    value={draft.key_action}
                    disabled={saving}
                    options={[
                      { value: "keep", label: t("保留已保存密钥") },
                      { value: "replace", label: t("替换密钥") },
                      { value: "clear", label: t("显式清空密钥") },
                    ]}
                    onValueChange={(key_action) =>
                      changeConnection({
                        key_action: key_action as ImageGenerationKeyAction,
                        api_key: "",
                      })
                    }
                  />
                </FormField>

                {draft.key_action === "replace" && (
                  <FormField label={t("新的 API 密钥")}>
                    <SecretInput
                      value={draft.api_key}
                      disabled={saving}
                      autoComplete="new-password"
                      spellCheck={false}
                      onChange={(event) => changeConnection({ api_key: event.target.value })}
                    />
                  </FormField>
                )}

                {draft.key_action === "clear" && (
                  <p className="text-xs text-subtle">
                    {t("保存后将删除独立密钥；仅适用于无需密钥的上游。")}
                  </p>
                )}

                {crossOrigin && (
                  <div
                    role="status"
                    className="flex items-start gap-2 rounded-lg border border-warning/30 bg-warning-soft px-3 py-2 text-xs text-warning"
                  >
                    <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                    <span className="min-w-0 break-words">
                      {t("独立地址已跨源变更，必须替换密钥或显式清空，不能保留旧密钥。")}
                    </span>
                  </div>
                )}
              </div>
            )}

            <FormField label={t("图片模型")}>
              <div className="flex items-center gap-2">
                <Combobox
                  ref={modelCombobox}
                  mono
                  value={draft.image_model}
                  options={comboboxOptions}
                  disabled={saving}
                  ariaLabel={t("图片模型")}
                  placeholder={t("手动输入图片模型标识，可留空")}
                  onChange={(image_model) =>
                    setDraft((current) => ({ ...current, image_model }))
                  }
                  className="flex-1"
                />
                <Button
                  variant="secondary"
                  size="md"
                  loading={discovering}
                  disabled={saving || discovering || !canDiscover}
                  onClick={() => void discover()}
                >
                  {!discovering && <Search className="h-3.5 w-3.5" />}
                  <span>{discovering ? t("获取中…") : t("获取模型")}</span>
                </Button>
              </div>
            </FormField>

            {discoveryError && (
              <div
                role="alert"
                className="flex items-start gap-2 rounded-lg border border-danger/30 bg-danger-soft px-3 py-2 text-xs text-danger"
              >
                <AlertCircle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                <span className="min-w-0 break-words">
                  {t("获取候选失败，仍可手动填写：{error}", { error: discoveryError })}
                </span>
              </div>
            )}
            {discovered && !modelOptions.length && (
              <p className="text-xs text-subtle">
                {t("上游未返回候选模型，仍可手动填写。")}
              </p>
            )}
          </div>
        ) : (
          saved && (
            <div className="divide-y divide-border-subtle border-t border-border-subtle pt-1">
              <div className="flex items-center justify-between gap-4 py-2.5">
                <span className="text-[13px] font-medium text-primary">{t("连接方式")}</span>
                <Badge variant="neutral" size="sm">
                  {modeLabel(saved.mode)}
                </Badge>
              </div>

              {saved.mode === "existing" ? (
                <>
                  <div className="flex items-center justify-between gap-4 py-2.5">
                    <span className="text-[13px] font-medium text-primary">{t("已有连接")}</span>
                    <span className="truncate text-xs text-secondary">
                      {connectionOptions.find(
                        (option) => option.value === saved.connection_model_hash,
                      )?.label ||
                        saved.connection_model_hash ||
                        t("未设置")}
                    </span>
                  </div>
                  {connectionError && (
                    <div className="py-2.5">
                      <div
                        role="alert"
                        className="flex items-start gap-2 rounded-lg border border-danger/30 bg-danger-soft px-3 py-2 text-xs text-danger"
                      >
                        <AlertCircle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                        <span className="min-w-0 break-words">{connectionError}</span>
                      </div>
                    </div>
                  )}
                </>
              ) : (
                <>
                  <div className="flex items-center justify-between gap-4 py-2.5">
                    <span className="text-[13px] font-medium text-primary">
                      {saved.use_full_url ? t("完整生图请求 URL") : t("独立 API 地址")}
                    </span>
                    <span className="truncate font-mono text-xs text-secondary">
                      {saved.base_url || t("未设置")}
                    </span>
                  </div>
                  <div className="flex items-center justify-between gap-4 py-2.5">
                    <span className="text-[13px] font-medium text-primary">
                      {t("已保存的独立密钥")}
                    </span>
                    <Badge variant={saved.has_api_key ? "success" : "neutral"} size="sm">
                      {saved.has_api_key ? t("已设置") : t("未设置")}
                    </Badge>
                  </div>
                </>
              )}

              <div className="flex items-center justify-between gap-4 py-2.5 last:pb-0">
                <span className="text-[13px] font-medium text-primary">{t("图片模型")}</span>
                <span className="truncate font-mono text-xs text-secondary">
                  {saved.image_model || t("省略模型，由上游决定")}
                </span>
              </div>
            </div>
          )
        )}

        <div className="space-y-1 text-xs text-subtle leading-relaxed">
          <p>{t("图片模型留空时请求不传 model，由上游决定默认模型；并非所有上游都支持。")}</p>
          <p>{t("获取模型只读取候选列表，不验证生图能力，也不会生成图片。发现失败不影响手动填写。")}</p>
        </div>

        {saved && (
          <div className="space-y-2.5 rounded-lg border border-border-subtle bg-muted/45 p-3.5">
            <div className="flex items-center justify-between gap-4">
              <span className="text-xs font-medium text-secondary">{t("已保存配置状态")}</span>
              <Badge variant={saved.configured ? "success" : "warning"} size="sm">
                {saved.configured ? t("配置完整，未验证生图能力") : t("配置未完成")}
              </Badge>
            </div>
            {saved.configuration_error && (
              <div
                role="alert"
                className="flex items-start gap-2 rounded-lg border border-danger/30 bg-danger-soft px-3 py-2 text-xs text-danger"
              >
                <AlertCircle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                <span className="min-w-0 break-words">
                  {t("已保存配置错误：{error}", { error: saved.configuration_error })}
                </span>
              </div>
            )}
            {saved.endpoint_url && (
              <div className="space-y-1 border-t border-border-subtle pt-2.5">
                <div className="text-[11px] font-medium text-subtle">
                  {t("已保存配置的生图地址")}
                </div>
                <code className="block break-all font-mono text-xs text-primary select-all">
                  {saved.endpoint_url}
                </code>
              </div>
            )}
          </div>
        )}
      </div>
    </SectionCard>
  );
}
