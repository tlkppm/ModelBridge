import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  Building2,
  Check,
  Copy,
  Layers,
  LayoutGrid,
  Play,
  Plus,
  Square,
  Terminal,
} from "lucide-react";
import { useI18n } from "../../i18n/store";
import { api, type Model, type ModelInput, type ProviderConnection } from "../../shared/api";
import { appStore, useAppStore } from "../../shared/store/appStore";
import { modelProviderName } from "../../shared/utils/modelProvider";
import { cn } from "../../shared/lib/cn";
import {
  Badge,
  Button,
  ConfirmDialog,
  FormField,
  Input,
  Modal,
  SecretInput,
  Switch,
  Tooltip,
  notify,
} from "../../components/ui";
import { PageShell } from "../../shell/PageShell";
import {
  CursorCaGate,
  CursorCaProvider,
  CursorModelGate,
  CursorModelProvider,
} from "./CursorGates";
import {
  CursorModelCards,
  cursorModelGroups,
  type CursorModelGroup,
  type CursorModelGrouping,
} from "./CursorModelCards";
import {
  CursorModelEditor,
  emptyCursorModelDraft,
  type CursorModelDraft,
} from "./CursorModelEditor";
import { CursorModelTestResult, type CursorModelTestState } from "./CursorModelTestResult";
import { LegacyModelImport } from "./LegacyModelImport";
import {
  ProviderConnectionsCard,
  parseHeadersJson,
  parseJsonObject,
  tryParseHeadersJson,
  tryParseJsonObject,
} from "./ProviderConnectionsCard";

export function CursorSettingsPage() {
  useI18n();
  const { models, cursorHarness, cursorBusy } = useAppStore();
  const [draft, setDraft] = useState<CursorModelDraft | null>(null);
  const [editing, setEditing] = useState<Model | null>(null);
  const [modelOptions, setModelOptions] = useState<string[]>([]);
  const [discovering, setDiscovering] = useState(false);
  const [caCommand, setCaCommand] = useState<string | null>(null);
  const [caCommandCopied, setCaCommandCopied] = useState(false);
  const [waitingForCaRefresh, setWaitingForCaRefresh] = useState(false);
  const [deleting, setDeleting] = useState<Model | null>(null);
  const [deletingBusy, setDeletingBusy] = useState(false);
  const [confirmDisableTakeover, setConfirmDisableTakeover] = useState(false);
  const [testingModelHashes, setTestingModelHashes] = useState<Set<string>>(() => new Set());
  const [modelTestResults, setModelTestResults] = useState<Map<string, CursorModelTestState>>(
    () => new Map(),
  );
  const [savingAndTesting, setSavingAndTesting] = useState(false);
  const [batchTesting, setBatchTesting] = useState(false);
  const [grouping, setGrouping] = useState<CursorModelGrouping>("flat");
  const [settingsGroup, setSettingsGroup] = useState<CursorModelGroup | null>(null);
  const [groupNameDraft, setGroupNameDraft] = useState("");
  const [groupBaseUrlDraft, setGroupBaseUrlDraft] = useState("");
  const [groupApiKeyDraft, setGroupApiKeyDraft] = useState("");
  const [groupSettingsBusy, setGroupSettingsBusy] = useState(false);
  const [providers, setProviders] = useState<ProviderConnection[]>([]);

  const providersRequestId = useRef(0);
  const activeModelTests = useRef(
    new Map<string, { testId: string; controller: AbortController; cancelling: boolean }>(),
  );

  const caReady = cursorHarness?.ca === "ready";
  const cursorTakenOver = cursorHarness?.settings_applied ?? false;
  const takeoverLabel = cursorTakenOver ? t("关闭接管 Cursor") : t("开启接管 Cursor");

  const testTargets = useMemo(
    () => models.map((model) => ({ model_hash: model.model_hash, display_name: model.display_name })),
    [models],
  );
  const providerGroups = useMemo(() => cursorModelGroups(models, "provider"), [models]);
  const typeGroups = useMemo(() => cursorModelGroups(models, "type"), [models]);
  const canGroupByProvider = providerGroups.length > 1;
  const canGroupByType = typeGroups.length > 1;

  const refreshProviders = useCallback(async (silent = false) => {
    const requestId = ++providersRequestId.current;
    try {
      const next = await api.providers();
      if (requestId === providersRequestId.current) {
        setProviders(next);
      }
    } catch (cause) {
      if (!silent && requestId === providersRequestId.current) {
        notify.error(errorText(cause));
      }
    }
  }, []);

  const handleProvidersChanged = useCallback(async () => {
    await Promise.all([appStore.refresh(), refreshProviders()]);
  }, [refreshProviders]);

  useEffect(() => {
    void refreshProviders(false);
  }, [models, refreshProviders]);

  useEffect(() => {
    const running = activeModelTests.current;
    return () => {
      for (const active of running.values()) {
        active.cancelling = true;
        active.controller.abort();
      }
      running.clear();
    };
  }, []);

  useEffect(() => {
    if (
      (grouping === "provider" && !canGroupByProvider) ||
      (grouping === "type" && !canGroupByType)
    ) {
      setGrouping("flat");
    }
  }, [canGroupByProvider, canGroupByType, grouping]);

  useEffect(() => {
    if (!caCommand) {
      setCaCommandCopied(false);
      return;
    }
    let active = true;
    void api
      .copyCursorText(caCommand)
      .then(() => {
        if (!active) return;
        setCaCommandCopied(true);
        notify.success(t("安装命令已自动复制到剪贴板"));
      })
      .catch((cause) => {
        if (!active) return;
        setCaCommandCopied(false);
        notify.warning(
          t("自动复制命令失败，请手动复制：{error}", { error: errorText(cause) }),
          5000,
        );
      });
    return () => {
      active = false;
    };
  }, [caCommand]);

  const copyCaCommand = () => {
    if (!caCommand) return;
    void api
      .copyCursorText(caCommand)
      .then(() => {
        setCaCommandCopied(true);
        notify.success(t("安装命令已复制到剪贴板"));
      })
      .catch((cause) => {
        notify.error(
          t("复制安装命令失败，请手动复制：{error}", { error: errorText(cause) }),
          5000,
        );
      });
  };

  const initializeCa = async () => {
    const status = await appStore.initializeCursorCa();
    if (status?.ca === "untrusted" && status.ca_install_command) {
      setCaCommand(status.ca_install_command);
    } else if (status?.ca === "ready") {
      notify.success(t("本地 CA 初始化完成"));
    }
  };

  const openCaTerminal = (command: string) => {
    void api
      .openCursorCaInstallTerminal(command)
      .catch((cause) => notify.error(errorText(cause)));
    setCaCommand(null);
    setWaitingForCaRefresh(true);
  };

  const refreshCa = async () => {
    await Promise.all([appStore.refresh(), refreshProviders(true)]);
    if (appStore.getSnapshot().cursorHarness?.ca !== "ready") {
      setWaitingForCaRefresh(false);
    }
  };

  const openNew = () => {
    const next = emptyCursorModelDraft();
    next.model.sort_order = models.length + 1;
    setEditing(null);
    setModelOptions([]);
    setDraft(next);
  };

  const openEdit = (model: Model) => {
    setEditing(model);
    setModelOptions([model.model_id]);
    setDraft({
      providerId: `builtin/${model.type}`,
      model: modelInput(model),
      openAIExtraParamsText: JSON.stringify(model.openai_extra_params, null, 2),
      customHeadersText: JSON.stringify(model.custom_headers, null, 2),
      anthropicExtraParamsText: JSON.stringify(model.anthropic_extra_params, null, 2),
    });
  };

  const discover = async (): Promise<boolean> => {
    if (!draft) return false;
    setDiscovering(true);
    try {
      const customHeaders = draft.model.custom_headers_enabled
        ? parseHeadersJson(draft.customHeadersText)
        : {};
      const result = await api.discoverModels({
        type: draft.model.type,
        base_url: draft.model.base_url.trim(),
        api_key: draft.model.api_key.trim(),
        custom_headers_enabled: draft.model.custom_headers_enabled,
        custom_headers: customHeaders,
      });
      const unique = [...new Set(result.models)];
      setModelOptions(unique);
      if (unique.length === 0) {
        notify.info(t("接口未返回可用模型列表"));
      } else {
        notify.success(t("已获取 {count} 个模型", { count: unique.length }));
      }
      return true;
    } catch (cause) {
      notify.error(errorText(cause));
      return false;
    } finally {
      setDiscovering(false);
    }
  };

  const persist = async (): Promise<Model | null> => {
    if (!draft) return null;
    const input = draftInput(draft);
    const saved = editing
      ? await appStore.updateCursorModel(editing.model_hash, input)
      : (await appStore.createModels([input]))?.[0] ?? null;
    if (saved) {
      await refreshProviders(true);
    }
    return saved;
  };

  const save = async () => {
    try {
      const saved = await persist();
      if (saved) {
        notify.success(editing ? t("模型配置已更新") : t("模型已添加"));
        setDraft(null);
        setEditing(null);
      }
    } catch (cause) {
      notify.error(errorText(cause));
    }
  };

  const cancelModelTest = async (modelHash: string) => {
    const active = activeModelTests.current.get(modelHash);
    if (!active || active.cancelling) return;
    active.cancelling = true;
    active.controller.abort();
    try {
      await api.cancelModelTest(modelHash, active.testId);
    } catch (cause) {
      notify.error(t("取消测试失败：{error}", { error: errorText(cause) }), 5000);
    }
  };

  const cancelAllModelTests = async () => {
    await Promise.all(
      [...activeModelTests.current.keys()].map((modelHash) => cancelModelTest(modelHash)),
    );
  };

  const testModel = async (
    model: { model_hash: string; display_name: string },
    announce = true,
  ): Promise<"success" | "failure" | "cancelled"> => {
    if (activeModelTests.current.has(model.model_hash)) {
      await cancelModelTest(model.model_hash);
      return "cancelled";
    }
    const active = {
      testId: crypto.randomUUID(),
      controller: new AbortController(),
      cancelling: false,
    };
    activeModelTests.current.set(model.model_hash, active);
    setTestingModelHashes((current) => new Set(current).add(model.model_hash));
    try {
      const result = await api.testModel(
        model.model_hash,
        active.testId,
        active.controller.signal,
      );
      setModelTestResults((current) =>
        new Map(current).set(model.model_hash, { status: "success", result }),
      );
      if (announce) {
        notify.success(
          t("模型 {model} 连通性测试成功（{duration} ms）", {
            model: model.display_name,
            duration: result.duration_ms,
          }),
        );
      }
      return "success";
    } catch (cause) {
      if (active.cancelling || active.controller.signal.aborted) {
        setModelTestResults((current) =>
          new Map(current).set(model.model_hash, { status: "cancelled" }),
        );
        return "cancelled";
      }
      const error = errorText(cause);
      setModelTestResults((current) =>
        new Map(current).set(model.model_hash, { status: "error", error }),
      );
      if (announce) {
        notify.error(t("连通性测试失败：{error}", { error }), 5000);
      }
      return "failure";
    } finally {
      if (activeModelTests.current.get(model.model_hash) === active) {
        activeModelTests.current.delete(model.model_hash);
      }
      setTestingModelHashes((current) => {
        const next = new Set(current);
        next.delete(model.model_hash);
        return next;
      });
    }
  };

  const saveAndTest = async () => {
    setSavingAndTesting(true);
    let saved: Model | null = null;
    try {
      saved = await persist();
    } catch (cause) {
      notify.error(errorText(cause));
    } finally {
      setSavingAndTesting(false);
    }
    if (!saved) return;
    setEditing(saved);
    await testModel(saved);
    await Promise.all([appStore.refresh(), refreshProviders(true)]);
  };

  const testAllModels = async () => {
    if (!testTargets.length || batchTesting) return;
    setBatchTesting(true);
    try {
      const results = await Promise.all(testTargets.map((model) => testModel(model, false)));
      const successful = results.filter((result) => result === "success").length;
      const failed = results.filter((result) => result === "failure").length;
      const cancelled = results.filter((result) => result === "cancelled").length;
      if (cancelled > 0) {
        notify.warning(
          t("连通性测试已取消：成功 {successful}，失败 {failed}", { successful, failed }),
          5000,
        );
      } else if (failed === 0) {
        notify.success(t("全部 {count} 个模型连通性测试成功", { count: testTargets.length }));
      } else {
        notify.warning(
          t("连通性测试完成：成功 {successful}，失败 {failed}", { successful, failed }),
          5000,
        );
      }
    } finally {
      setBatchTesting(false);
    }
  };

  const duplicateModel = async (model: Model) => {
    const names = new Set(models.map((item) => item.display_name));
    const baseName = t("{name} 副本", { name: model.display_name });
    let displayName = baseName;
    let suffix = 2;
    while (names.has(displayName)) {
      displayName = `${baseName} ${suffix}`;
      suffix += 1;
    }
    const created = await appStore.createModels([
      {
        ...modelInput(model),
        sort_order: models.length + 1,
        display_name: displayName,
      },
    ]);
    if (created) {
      await refreshProviders(true);
      notify.success(t("模型已复制"));
    }
  };

  const confirmDeleteModel = async () => {
    if (!deleting) return;
    const target = deleting;
    setDeletingBusy(true);
    try {
      await appStore.deleteModel(target.model_hash);
      await refreshProviders(true);
      if (!appStore.getSnapshot().error) {
        notify.success(t("已删除模型「{name}」", { name: target.display_name }));
      }
      setDeleting(null);
    } finally {
      setDeletingBusy(false);
    }
  };

  const openGroupSettings = (group: CursorModelGroup) => {
    setGroupNameDraft(
      group.models.find((model) => model.group_name?.trim())?.group_name?.trim() ?? "",
    );
    setGroupBaseUrlDraft(sharedValue(group.models.map((model) => model.base_url)) ?? "");
    setGroupApiKeyDraft(sharedValue(group.models.map((model) => model.api_key)) ?? "");
    setSettingsGroup(group);
  };

  const saveGroupSettings = async () => {
    if (!settingsGroup) return;
    const group_name = groupNameDraft.trim() || null;
    const base_url = groupBaseUrlDraft.trim();
    const api_key = groupApiKeyDraft.trim();
    setGroupSettingsBusy(true);
    try {
      let updatedCount = 0;
      for (const model of settingsGroup.models) {
        const input: ModelInput = {
          ...modelInput(model),
          group_name,
          ...(base_url ? { base_url } : {}),
          ...(api_key ? { api_key } : {}),
        };
        if (
          input.group_name === (model.group_name ?? null) &&
          input.base_url === model.base_url &&
          input.api_key === model.api_key
        ) {
          continue;
        }
        await api.updateModel(model.model_hash, input);
        updatedCount += 1;
      }
      if (updatedCount > 0) {
        await Promise.all([appStore.refresh(), refreshProviders(true)]);
        notify.success(t("已更新 {count} 个模型的分组设置", { count: updatedCount }));
      }
      setSettingsGroup(null);
    } catch (cause) {
      notify.error(errorText(cause));
    } finally {
      setGroupSettingsBusy(false);
    }
  };

  const reorderModels = useCallback(async (modelHashes: string[]) => {
    await appStore.reorderCursorModels(modelHashes);
  }, []);

  const editorTestState = editing ? modelTestResults.get(editing.model_hash) : undefined;
  const editorTesting = Boolean(editing && testingModelHashes.has(editing.model_hash));

  const closeEditor = () => {
    if (savingAndTesting) return;
    if (editing && editorTesting) {
      void cancelModelTest(editing.model_hash);
    }
    setDraft(null);
    setEditing(null);
  };

  const groupFallbackDomain = settingsGroup?.models[0]
    ? modelProviderName({ group_name: null, base_url: settingsGroup.models[0].base_url })
    : settingsGroup?.label ?? "";

  const toolbar =
    caReady && testTargets.length > 0 ? (
      <>
        <div className="flex flex-wrap items-center gap-2.5">
          <div
            role="group"
            aria-label={t("模型分组方式")}
            className="inline-flex items-center gap-1 rounded-lg border border-border-default bg-muted p-0.5"
          >
            <button
              type="button"
              aria-pressed={grouping === "flat"}
              onClick={() => setGrouping("flat")}
              className={cn(
                "inline-flex items-center gap-1.5 rounded-md border px-3 py-1.5 text-[13px] font-medium transition-all outline-none",
                grouping === "flat"
                  ? "border-border-default bg-elevated text-primary shadow-[var(--shadow-sm)]"
                  : "border-transparent text-secondary hover:text-primary",
              )}
            >
              <LayoutGrid className="h-3.5 w-3.5" />
              <span>{t("默认平铺")}</span>
            </button>
            {canGroupByProvider && (
              <button
                type="button"
                aria-pressed={grouping === "provider"}
                onClick={() => setGrouping("provider")}
                className={cn(
                  "inline-flex items-center gap-1.5 rounded-md border px-3 py-1.5 text-[13px] font-medium transition-all outline-none",
                  grouping === "provider"
                    ? "border-border-default bg-elevated text-primary shadow-[var(--shadow-sm)]"
                    : "border-transparent text-secondary hover:text-primary",
                )}
              >
                <Building2 className="h-3.5 w-3.5" />
                <span>{t("按供应商")}</span>
              </button>
            )}
            {canGroupByType && (
              <button
                type="button"
                aria-pressed={grouping === "type"}
                onClick={() => setGrouping("type")}
                className={cn(
                  "inline-flex items-center gap-1.5 rounded-md border px-3 py-1.5 text-[13px] font-medium transition-all outline-none",
                  grouping === "type"
                    ? "border-border-default bg-elevated text-primary shadow-[var(--shadow-sm)]"
                    : "border-transparent text-secondary hover:text-primary",
                )}
              >
                <Layers className="h-3.5 w-3.5" />
                <span>{t("按类型")}</span>
              </button>
            )}
          </div>
          <span className="text-[13px] tabular-nums text-secondary">
            {t("共 {count} 个模型", { count: models.length })}
          </span>
        </div>

        <Button
          variant={batchTesting ? "danger" : "default"}
          size="sm"
          disabled={cursorBusy || (!batchTesting && testingModelHashes.size > 0)}
          onClick={() => void (batchTesting ? cancelAllModelTests() : testAllModels())}
        >
          {batchTesting ? (
            <Square className="h-3.5 w-3.5" />
          ) : (
            <Play className="h-3.5 w-3.5" />
          )}
          <span>{batchTesting ? t("取消全部测试") : t("一键测试")}</span>
        </Button>
      </>
    ) : undefined;

  return (
    <>
      <PageShell
        title="Grok Build"
        badge={
          <div className="flex items-center gap-1.5">
            <Badge variant={cursorTakenOver ? "success" : "neutral"}>
              {cursorTakenOver ? t("已接管") : t("未接管")}
            </Badge>
            {cursorHarness && !caReady && (
              <Badge variant="warning">{t("CA 未就绪")}</Badge>
            )}
          </div>
        }
        actions={
          <>
            <Tooltip
              content={
                !cursorTakenOver && !caReady
                  ? t("请先初始化本地 CA 后再开启接管")
                  : takeoverLabel
              }
            >
              <div className="inline-flex h-8 items-center gap-2 rounded-lg border border-border-default bg-surface px-2.5 text-xs text-secondary shadow-[var(--shadow-sm)]">
                <span className="select-none whitespace-nowrap">{t("接管 Cursor")}</span>
                <Switch
                  size="sm"
                  checked={cursorTakenOver}
                  disabled={cursorBusy || (!cursorTakenOver && !caReady)}
                  ariaLabel={takeoverLabel}
                  onCheckedChange={(enabled) => {
                    if (enabled) void appStore.setCursorEnabled(true);
                    else setConfirmDisableTakeover(true);
                  }}
                />
              </div>
            </Tooltip>
            <Tooltip content={caReady ? t("添加模型") : t("请先初始化 CA")}>
              <span className="inline-flex">
                <Button
                  variant="primary"
                  size="sm"
                  disabled={!caReady || cursorBusy}
                  onClick={openNew}
                >
                  <Plus className="h-3.5 w-3.5" />
                  <span>{t("添加模型")}</span>
                </Button>
              </span>
            </Tooltip>
          </>
        }
        toolbar={toolbar}
        showRefresh
        onRefresh={() => {
          void appStore.refresh();
          void refreshProviders(false);
        }}
      >
        <CursorCaProvider>
          <CursorCaGate
            busy={cursorBusy}
            waitingForRefresh={waitingForCaRefresh}
            onInitialize={() => void initializeCa()}
            onRefresh={() => void refreshCa()}
            onOpenTerminal={openCaTerminal}
          >
            <div className="flex flex-col gap-5">
              <ProviderConnectionsCard
                providers={providers}
                disabled={cursorBusy}
                onChanged={handleProvidersChanged}
              />
              <LegacyModelImport>
                {({ busy: importingLegacyModels, previewing, open }) => (
                  <CursorModelProvider>
                    <CursorModelGate
                      busy={cursorBusy || importingLegacyModels}
                      previewingImport={previewing}
                      onAdd={openNew}
                      onImport={open}
                    >
                      <CursorModelCards
                        models={models}
                        pluginModels={[]}
                        providers={providers}
                        grouping={grouping}
                        disabled={cursorBusy}
                        testingModelHashes={testingModelHashes}
                        testResults={modelTestResults}
                        onTest={(model) => void testModel(model)}
                        onEdit={openEdit}
                        onDuplicate={(model) => void duplicateModel(model)}
                        onDelete={setDeleting}
                        onTestPluginModel={(model) =>
                          void testModel({
                            model_hash: model.id,
                            display_name: model.displayName,
                          })
                        }
                        onReorder={reorderModels}
                        onGroupSettings={openGroupSettings}
                      />
                    </CursorModelGate>
                  </CursorModelProvider>
                )}
              </LegacyModelImport>
            </div>
          </CursorCaGate>
        </CursorCaProvider>
      </PageShell>

      <ConfirmDialog
        open={confirmDisableTakeover}
        title={t("关闭接管 Cursor？")}
        variant="danger"
        size="md"
        cancelLabel={t("取消")}
        confirmLabel={t("关闭接管")}
        onCancel={() => setConfirmDisableTakeover(false)}
        onConfirm={() => {
          setConfirmDisableTakeover(false);
          void appStore.setCursorEnabled(false);
        }}
      >
        <p className="text-xs leading-relaxed text-secondary">
          {t(
            "关闭后将移除 Cursor 本地代理配置。如果你需要登录官方账号，通常不需要关闭操作，推荐直接登录你的账号即可（BYOK 模型与官方账号的模型已支持无缝衔接）。是否继续关闭并清理代理？",
          )}
        </p>
      </ConfirmDialog>

      <Modal
        open={draft !== null}
        onOpenChange={(next) => {
          if (!next) closeEditor();
        }}
        title={editing ? t("编辑模型") : t("添加模型")}
        description={
          editing
            ? t("修改模型连接参数、上下文上限或高级 JSON 配置。")
            : t("从常用服务商预设快速开始，或手动配置兼容 OpenAI / Anthropic 的上游模型。")
        }
        size="xl"
        preventClose={savingAndTesting}
        footer={
          <div className="flex w-full flex-wrap items-center justify-between gap-2">
            <Button
              variant="ghost"
              size="sm"
              disabled={savingAndTesting}
              onClick={closeEditor}
            >
              {t("取消")}
            </Button>
            <div className="flex flex-wrap items-center gap-2">
              <Button
                variant={editorTesting ? "danger-ghost" : "default"}
                size="sm"
                loading={savingAndTesting}
                disabled={cursorBusy || savingAndTesting}
                onClick={() =>
                  void (editorTesting && editing
                    ? cancelModelTest(editing.model_hash)
                    : saveAndTest())
                }
              >
                {!savingAndTesting &&
                  (editorTesting ? (
                    <Square className="h-3.5 w-3.5" />
                  ) : (
                    <Play className="h-3.5 w-3.5" />
                  ))}
                <span>
                  {savingAndTesting
                    ? t("处理中")
                    : editorTesting
                      ? t("取消测试")
                      : t("保存并测试")}
                </span>
              </Button>
              <Button
                variant="primary"
                size="sm"
                loading={cursorBusy && !savingAndTesting && !editorTesting}
                disabled={cursorBusy || savingAndTesting || editorTesting}
                onClick={() => void save()}
              >
                {t("保存")}
              </Button>
            </div>
          </div>
        }
      >
        {draft && (
          <div className="space-y-4">
            {(editorTesting || editorTestState) && (
              <CursorModelTestResult state={editorTestState} testing={editorTesting} />
            )}
            <CursorModelEditor
              draft={draft}
              modelOptions={modelOptions}
              discovering={discovering}
              providers={providers}
              disabled={savingAndTesting}
              onChange={setDraft}
              onDiscover={discover}
            />
          </div>
        )}
      </Modal>

      <ConfirmDialog
        open={caCommand !== null}
        title={t("安装本地 CA")}
        description={t("需要系统管理员授权以信任本地 CA 证书。")}
        size="lg"
        cancelLabel={t("关闭")}
        confirmLabel={t("打开终端")}
        onCancel={() => setCaCommand(null)}
        onConfirm={() => {
          if (caCommand) openCaTerminal(caCommand);
        }}
      >
        {caCommand && (
          <div className="space-y-3">
            <p className="text-xs leading-relaxed text-secondary">
              {caCommandCopied
                ? t("安装命令已自动复制。点击“打开终端”，将命令粘贴到终端中执行并按提示输入密码。")
                : t("请复制下方命令，点击“打开终端”后粘贴执行并按提示输入密码。")}
            </p>
            <div className="overflow-hidden rounded-xl border border-border-default bg-muted">
              <div className="flex items-center justify-between gap-2 border-b border-border-subtle px-3.5 py-2">
                <span className="inline-flex items-center gap-1.5 text-[11px] font-medium text-secondary">
                  <Terminal className="h-3.5 w-3.5" />
                  <span>{t("终端命令")}</span>
                </span>
                <Button variant="ghost" size="xs" onClick={copyCaCommand}>
                  {caCommandCopied ? (
                    <Check className="h-3.5 w-3.5 text-success" />
                  ) : (
                    <Copy className="h-3.5 w-3.5" />
                  )}
                  <span>{caCommandCopied ? t("已复制") : t("复制命令")}</span>
                </Button>
              </div>
              <pre className="m-0 overflow-x-auto p-3.5 font-mono text-xs leading-relaxed text-primary select-all">
                {caCommand}
              </pre>
            </div>
          </div>
        )}
      </ConfirmDialog>

      <Modal
        open={settingsGroup !== null}
        onOpenChange={(next) => {
          if (!next && !groupSettingsBusy) setSettingsGroup(null);
        }}
        title={t("分组设置")}
        description={
          settingsGroup
            ? t("批量修改分组「{label}」下的 {count} 个模型。", {
                label: settingsGroup.label,
                count: settingsGroup.models.length,
              })
            : undefined
        }
        size="md"
        preventClose={groupSettingsBusy || cursorBusy}
        footer={
          <>
            <Button
              variant="ghost"
              size="sm"
              disabled={groupSettingsBusy || cursorBusy}
              onClick={() => setSettingsGroup(null)}
            >
              {t("取消")}
            </Button>
            <Button
              variant="primary"
              size="sm"
              loading={groupSettingsBusy || cursorBusy}
              onClick={() => void saveGroupSettings()}
            >
              {t("保存")}
            </Button>
          </>
        }
      >
        {settingsGroup && (
          <div className="space-y-4">
            <FormField
              label={t("分组名称")}
              hint={t(
                "应用于该分组下的全部模型，并作为 Cursor 模型选择器中的徽章标签；清空则恢复显示服务器域名。",
              )}
            >
              <Input
                placeholder={groupFallbackDomain}
                disabled={groupSettingsBusy || cursorBusy}
                value={groupNameDraft}
                onChange={(event) => setGroupNameDraft(event.target.value)}
              />
            </FormField>
            <FormField
              label={t("服务器地址")}
              hint={t("修改后应用于该分组下的全部模型；留空保持各模型现有配置不变。")}
            >
              <Input
                mono
                placeholder={t("留空保持不变")}
                disabled={groupSettingsBusy || cursorBusy}
                value={groupBaseUrlDraft}
                onChange={(event) => setGroupBaseUrlDraft(event.target.value)}
              />
            </FormField>
            <FormField
              label="API Key"
              hint={t("修改后应用于该分组下的全部模型；留空保持各模型现有配置不变。")}
            >
              <SecretInput
                placeholder={t("留空保持不变")}
                autoComplete="off"
                disabled={groupSettingsBusy || cursorBusy}
                value={groupApiKeyDraft}
                onChange={(event) => setGroupApiKeyDraft(event.target.value)}
              />
            </FormField>
          </div>
        )}
      </Modal>

      <ConfirmDialog
        open={deleting !== null}
        title={t("删除模型")}
        variant="danger"
        busy={deletingBusy}
        cancelLabel={t("取消")}
        confirmLabel={t("删除")}
        onCancel={() => {
          if (!deletingBusy) setDeleting(null);
        }}
        onConfirm={() => void confirmDeleteModel()}
      >
        <p className="text-xs leading-relaxed text-secondary">
          {deleting
            ? t("确定删除模型「{name}」吗？删除后无法恢复。", {
                name: deleting.display_name,
              })
            : t("确定删除这个模型吗？")}
        </p>
      </ConfirmDialog>
    </>
  );
}

function modelInput(model: Model): ModelInput {
  const {
    model_hash: _hash,
    created_at_ms: _created,
    updated_at_ms: _updated,
    ...input
  } = model;
  return input;
}

function sharedValue(values: string[]): string | null {
  const [first, ...rest] = values;
  if (first === undefined) return null;
  return rest.every((value) => value === first) ? first : null;
}

function draftInput(draft: CursorModelDraft): ModelInput {
  const isOpenAI = draft.model.type === "openai";
  const openaiExtraParams =
    isOpenAI && draft.model.openai_extra_params_enabled
      ? parseJsonObject(draft.openAIExtraParamsText, t("OpenAI 额外参数"))
      : tryParseJsonObject(draft.openAIExtraParamsText) ?? draft.model.openai_extra_params;
  const anthropicExtraParams =
    !isOpenAI && draft.model.anthropic_extra_params_enabled
      ? parseJsonObject(draft.anthropicExtraParamsText, t("Anthropic 额外参数"))
      : tryParseJsonObject(draft.anthropicExtraParamsText) ??
        draft.model.anthropic_extra_params;
  const customHeaders = draft.model.custom_headers_enabled
    ? parseHeadersJson(draft.customHeadersText)
    : tryParseHeadersJson(draft.customHeadersText) ?? draft.model.custom_headers;

  const model: ModelInput = {
    ...draft.model,
    display_name: draft.model.display_name.trim(),
    group_name: draft.model.group_name?.trim() || null,
    base_url: draft.model.base_url.trim(),
    api_key: draft.model.api_key.trim(),
    tooltip_data: draft.model.tooltip_data.trim(),
    model_id: draft.model.model_id.trim(),
    openai_extra_params: openaiExtraParams,
    custom_headers: customHeaders,
    anthropic_extra_params: anthropicExtraParams,
  };

  if (
    !model.display_name ||
    !model.base_url ||
    !model.api_key ||
    !model.tooltip_data ||
    !model.model_id
  ) {
    throw new Error(
      t("服务器地址或完整请求 URL、API Key、模型名称、显示名称和备注不能为空"),
    );
  }

  const numericChecks: readonly (readonly [string, number | null])[] = [
    [t("上下文窗口 Token"), model.context_window_tokens],
    [
      t("最大输出 Token"),
      isOpenAI ? model.max_completion_tokens : model.anthropic_max_tokens,
    ],
    ...(isOpenAI
      ? []
      : [[t("思考预算 Token"), model.thinking_budget_tokens] as const]),
  ];

  for (const [label, value] of numericChecks) {
    if (value !== null && (!Number.isSafeInteger(value) || value <= 0)) {
      throw new Error(t("{label} 必须是大于 0 的整数", { label }));
    }
  }

  return model;
}

function errorText(cause: unknown) {
  return cause instanceof Error ? cause.message : String(cause);
}
