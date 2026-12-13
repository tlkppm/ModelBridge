import { useCallback, useEffect, useState } from "react";
import {
  Activity,
  Check,
  Database,
  HardDrive,
  Languages,
  Moon,
  Palette,
  Pencil,
  Server,
  Sun,
  Trash2,
  Upload,
} from "lucide-react";
import {
  Badge,
  Button,
  ConfirmDialog,
  FormField,
  Input,
  SectionCard,
  Select,
  Switch,
  Tabs,
  TabsList,
  TabsTrigger,
  notify,
} from "../../components/ui";
import { setLocalePreference, useI18n, type LocalePreference } from "../../i18n/store";
import {
  api,
  type ProxySettings,
  type ProxySettingsInput,
  type StatisticsStorage,
  type StatisticsStorageScope,
  type TabSettings,
} from "../../shared/api";
import { cn } from "../../shared/lib/cn";
import { appStore, useAppStore } from "../../shared/store/appStore";
import { themeOptions } from "../../shared/theme/theme";
import { PageShell } from "../../shell/PageShell";
import { LegacyModelImport } from "../models/LegacyModelImport";
import { AppLifecycleSettingsCard } from "./AppLifecycleSettingsCard";
import { CommitSettingsCard } from "./CommitSettingsCard";
import { CursorRuntimeSettingsCard } from "./CursorRuntimeSettingsCard";
import { CursorTtsSettingsCard } from "./CursorTtsSettingsCard";
import { ExternalApiSettingsCard } from "./ExternalApiSettingsCard";
import { ImageGenerationSettingsCard } from "./ImageGenerationSettingsCard";
import { PricingSettingsCard } from "./PricingSettingsCard";
import { ProxySettingsCard } from "./ProxySettingsCard";
import { TabSettingsCard } from "./TabSettingsCard";

type SettingsCategory = "all" | "network" | "ai" | "general" | "data";

function formatBytes(value: number) {
  if (value < 1024) return `${value} B`;
  if (value < 1024 * 1024) return `${(value / 1024).toFixed(1)} KB`;
  if (value < 1024 * 1024 * 1024) return `${(value / (1024 * 1024)).toFixed(1)} MB`;
  return `${(value / (1024 * 1024 * 1024)).toFixed(1)} GB`;
}

function errorText(cause: unknown) {
  return cause instanceof Error ? cause.message : String(cause);
}

export function SettingsPage() {
  const { detailed, ports, theme } = useAppStore();
  const { preference, locale } = useI18n();
  const [category, setCategory] = useState<SettingsCategory>("all");
  const [proxyPort, setProxyPort] = useState(String(ports.proxy_port));
  const [servicePort, setServicePort] = useState(String(ports.service_port));
  const [editingPorts, setEditingPorts] = useState(false);
  const [savingPorts, setSavingPorts] = useState(false);
  const [storage, setStorage] = useState<StatisticsStorage | null>(null);
  const [confirmClear, setConfirmClear] = useState(false);
  const [clearScope, setClearScope] = useState<StatisticsStorageScope>("details");
  const [clearing, setClearing] = useState(false);
  const [outboundProxy, setOutboundProxy] = useState<ProxySettings | null>(null);
  const [proxyDraft, setProxyDraft] = useState<ProxySettingsInput>({
    mode: "default",
    address: "",
    auth_enabled: false,
    username: "",
    password: "",
  });
  const [editingProxy, setEditingProxy] = useState(false);
  const [savingProxy, setSavingProxy] = useState(false);
  const [tabSettings, setTabSettings] = useState<TabSettings | null>(null);
  const [tabDraft, setTabDraft] = useState<TabSettings>({ mode: "direct", address: "" });
  const [editingTab, setEditingTab] = useState(false);
  const [savingTab, setSavingTab] = useState(false);

  const loadSettings = useCallback(() => {
    const report = (cause: unknown) => notify.error(errorText(cause));
    void api.statisticsStorage().then(setStorage).catch(report);
    void api
      .proxySettings()
      .then((next) => {
        setOutboundProxy(next);
        setProxyDraft((current) =>
          editingProxy
            ? current
            : {
                mode: next.mode,
                address: next.address,
                auth_enabled: next.auth_enabled,
                username: next.username,
                password: "",
              },
        );
      })
      .catch(report);
    void api
      .tabSettings()
      .then((next) => {
        setTabSettings(next);
        setTabDraft((current) => (editingTab ? current : next));
      })
      .catch(report);
  }, [editingProxy, editingTab]);

  useEffect(() => {
    let active = true;
    const report = (cause: unknown) => {
      if (active) notify.error(errorText(cause));
    };
    void api
      .statisticsStorage()
      .then((next) => {
        if (active) setStorage(next);
      })
      .catch(report);
    void api
      .proxySettings()
      .then((next) => {
        if (!active) return;
        setOutboundProxy(next);
        setProxyDraft({
          mode: next.mode,
          address: next.address,
          auth_enabled: next.auth_enabled,
          username: next.username,
          password: "",
        });
      })
      .catch(report);
    void api
      .tabSettings()
      .then((next) => {
        if (!active) return;
        setTabSettings(next);
        setTabDraft(next);
      })
      .catch(report);
    return () => {
      active = false;
    };
  }, []);

  useEffect(() => {
    if (!editingPorts) {
      setProxyPort(String(ports.proxy_port));
      setServicePort(String(ports.service_port));
    }
  }, [ports.proxy_port, ports.service_port, editingPorts]);

  const parsePort = (value: string, label: string) => {
    const trimmed = value.trim();
    const port = Number(trimmed);
    if (!trimmed || !Number.isInteger(port) || port < 0 || port > 65_535) {
      throw new Error(`${label}${t("必须是 0–65535 之间的整数")}`);
    }
    return port;
  };

  const savePorts = async () => {
    try {
      const next = {
        proxy_port: parsePort(proxyPort, t("代理端口")),
        service_port: parsePort(servicePort, t("服务端口")),
      };
      setSavingPorts(true);
      if (await appStore.updatePorts(next)) {
        setEditingPorts(false);
        notify.success(t("端口设置已保存，重启软件后生效"), 4_000);
      }
    } catch (cause) {
      notify.error(errorText(cause));
    } finally {
      setSavingPorts(false);
    }
  };

  const editPorts = () => {
    setProxyPort(String(ports.proxy_port));
    setServicePort(String(ports.service_port));
    setEditingPorts(true);
  };

  const cancelPortEdit = () => {
    setProxyPort(String(ports.proxy_port));
    setServicePort(String(ports.service_port));
    setEditingPorts(false);
  };

  const clearStorage = async () => {
    try {
      setClearing(true);
      setStorage(await api.clearStatisticsStorage(clearScope));
      setConfirmClear(false);
      await appStore.refresh();
      notify.success(
        clearScope === "all" ? t("全部统计数据已清理") : t("详细记录已清理"),
      );
    } catch (cause) {
      notify.error(errorText(cause));
    } finally {
      setClearing(false);
    }
  };

  const editProxy = () => {
    if (!outboundProxy) return;
    setProxyDraft({
      mode: outboundProxy.mode,
      address: outboundProxy.address,
      auth_enabled: outboundProxy.auth_enabled,
      username: outboundProxy.username,
      password: "",
    });
    setEditingProxy(true);
  };

  const cancelProxyEdit = () => {
    if (outboundProxy) {
      setProxyDraft({
        mode: outboundProxy.mode,
        address: outboundProxy.address,
        auth_enabled: outboundProxy.auth_enabled,
        username: outboundProxy.username,
        password: "",
      });
    }
    setEditingProxy(false);
  };

  const saveProxy = async () => {
    try {
      setSavingProxy(true);
      const saved = await api.setProxySettings({
        ...proxyDraft,
        password: proxyDraft.password || undefined,
      });
      setOutboundProxy(saved);
      setProxyDraft({
        mode: saved.mode,
        address: saved.address,
        auth_enabled: saved.auth_enabled,
        username: saved.username,
        password: "",
      });
      setEditingProxy(false);
      notify.success(t("代理设置已保存"));
    } catch (cause) {
      notify.error(errorText(cause));
    } finally {
      setSavingProxy(false);
    }
  };

  const editTab = () => {
    if (!tabSettings) return;
    setTabDraft(tabSettings);
    setEditingTab(true);
  };

  const cancelTabEdit = () => {
    if (tabSettings) setTabDraft(tabSettings);
    setEditingTab(false);
  };

  const saveTab = async () => {
    try {
      if (tabDraft.mode === "custom" && !tabDraft.address.trim()) {
        throw new Error(t("TAB 服务地址不能为空"));
      }
      setSavingTab(true);
      const saved = await api.setTabSettings({
        ...tabDraft,
        address: tabDraft.address.trim(),
      });
      setTabSettings(saved);
      setTabDraft(saved);
      setEditingTab(false);
      notify.success(t("TAB 设置已保存"));
    } catch (cause) {
      notify.error(errorText(cause));
    } finally {
      setSavingTab(false);
    }
  };

  const refreshAll = async () => {
    loadSettings();
    await appStore.refresh();
  };

  const clearTitle =
    clearScope === "all"
      ? t("确定要清理全部统计数据吗？")
      : t("确定要清理详细记录吗？");
  const clearDescription =
    clearScope === "all"
      ? t("所有调用汇总、详细内容和追踪记录都会被删除。模型配置、CA 和应用设置不会受到影响，此操作无法撤销。")
      : t("仅删除请求、响应和追踪附件等详细内容，保留调用汇总、统计指标和配置。");

  const currentLanguageName =
    locale === "zh-CN"
      ? "简体中文"
      : locale === "pt-BR"
        ? "Português (Brasil)"
        : "English";

  const showNetwork = category === "all" || category === "network";
  const showAi = category === "all" || category === "ai";
  const showGeneral = category === "all" || category === "general";
  const showData = category === "all" || category === "data";
  const showGroupHeaders = category === "all";

  const reclaimableBytes = storage?.reclaimable_bytes ?? 0;

  return (
    <PageShell
      title={t("系统设置")}
      maxWidth="lg"
      showRefresh
      onRefresh={() => void refreshAll()}
      toolbar={
        <Tabs
          panelId="settings-panels"
          value={category}
          onValueChange={(next) => setCategory(next as SettingsCategory)}
        >
          <TabsList variant="segmented" className="flex-wrap">
            <TabsTrigger value="all">{t("全部")}</TabsTrigger>
            <TabsTrigger value="network">{t("网络与接入")}</TabsTrigger>
            <TabsTrigger value="ai">{t("AI 能力")}</TabsTrigger>
            <TabsTrigger value="general">{t("常规与外观")}</TabsTrigger>
            <TabsTrigger value="data">{t("数据与存储")}</TabsTrigger>
          </TabsList>
        </Tabs>
      }
    >
      <div id="settings-panels" role="tabpanel" aria-label={t("系统设置")} className="space-y-8">
        {showNetwork && (
          <div className="space-y-4">
            {showGroupHeaders && (
              <div className="flex items-center gap-2 px-1">
                <span className="text-xs font-semibold uppercase tracking-wider text-subtle">
                  {t("网络与接入")}
                </span>
                <div className="h-px flex-1 bg-border-subtle" />
              </div>
            )}

            <SectionCard
              icon={<Server className="h-4 w-4" />}
              title={t("端口设置")}
              action={
                editingPorts ? (
                  <div className="flex items-center gap-2">
                    <Button
                      variant="ghost"
                      size="sm"
                      disabled={savingPorts}
                      onClick={cancelPortEdit}
                    >
                      {t("取消")}
                    </Button>
                    <Button
                      variant="primary"
                      size="sm"
                      loading={savingPorts}
                      disabled={savingPorts}
                      onClick={() => void savePorts()}
                    >
                      {savingPorts ? t("保存中…") : t("保存")}
                    </Button>
                  </div>
                ) : (
                  <Button variant="secondary" size="sm" onClick={editPorts}>
                    <Pencil className="h-3.5 w-3.5" />
                    <span>{t("编辑")}</span>
                  </Button>
                )
              }
            >
              <div className="space-y-4">
                {editingPorts ? (
                  <div className="grid gap-4 sm:grid-cols-2">
                    <FormField
                      label={t("代理端口")}
                      hint={t("Grok Build 使用的本地代理端口；填写 0 时启动时随机选择。")}
                    >
                      <Input
                        mono
                        type="number"
                        min={0}
                        max={65535}
                        step={1}
                        disabled={savingPorts}
                        value={proxyPort}
                        onChange={(event) => setProxyPort(event.target.value)}
                      />
                    </FormField>
                    <FormField
                      label={t("服务端口")}
                      hint={t("桌面前端连接的本地管理服务端口；填写 0 时启动时随机选择。")}
                    >
                      <Input
                        mono
                        type="number"
                        min={0}
                        max={65535}
                        step={1}
                        disabled={savingPorts}
                        value={servicePort}
                        onChange={(event) => setServicePort(event.target.value)}
                      />
                    </FormField>
                  </div>
                ) : (
                  <div className="grid gap-3 sm:grid-cols-2">
                    <div className="rounded-lg border border-border-subtle bg-muted/45 px-3.5 py-2.5">
                      <div className="text-[11px] text-subtle">{t("代理端口")}</div>
                      <div className="mt-1 font-mono text-base font-semibold text-primary tabular-nums">
                        {ports.proxy_port}
                      </div>
                    </div>
                    <div className="rounded-lg border border-border-subtle bg-muted/45 px-3.5 py-2.5">
                      <div className="text-[11px] text-subtle">{t("服务端口")}</div>
                      <div className="mt-1 font-mono text-base font-semibold text-primary tabular-nums">
                        {ports.service_port}
                      </div>
                    </div>
                  </div>
                )}

                <p className="text-xs text-subtle leading-relaxed">
                  {t("端口被占用时会自动选择新的随机端口并保存。修改后需要重启软件才会生效。")}
                </p>
              </div>
            </SectionCard>

            <ExternalApiSettingsCard servicePort={ports.service_port} />
            <ProxySettingsCard
              settings={outboundProxy}
              draft={proxyDraft}
              editing={editingProxy}
              saving={savingProxy}
              onDraftChange={setProxyDraft}
              onEdit={editProxy}
              onCancel={cancelProxyEdit}
              onSave={() => void saveProxy()}
            />
            <TabSettingsCard
              settings={tabSettings}
              draft={tabDraft}
              editing={editingTab}
              saving={savingTab}
              onDraftChange={setTabDraft}
              onEdit={editTab}
              onCancel={cancelTabEdit}
              onSave={() => void saveTab()}
            />
          </div>
        )}

        {showAi && (
          <div className="space-y-4">
            {showGroupHeaders && (
              <div className="flex items-center gap-2 px-1">
                <span className="text-xs font-semibold uppercase tracking-wider text-subtle">
                  {t("AI 能力")}
                </span>
                <div className="h-px flex-1 bg-border-subtle" />
              </div>
            )}

            <CursorRuntimeSettingsCard />
            <ImageGenerationSettingsCard />
            <CursorTtsSettingsCard />
            <CommitSettingsCard />
            <PricingSettingsCard />
          </div>
        )}

        {showGeneral && (
          <div className="space-y-4">
            {showGroupHeaders && (
              <div className="flex items-center gap-2 px-1">
                <span className="text-xs font-semibold uppercase tracking-wider text-subtle">
                  {t("常规与外观")}
                </span>
                <div className="h-px flex-1 bg-border-subtle" />
              </div>
            )}

            <SectionCard icon={<Languages className="h-4 w-4" />} title={t("语言")}>
              <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
                <div className="min-w-0 space-y-0.5">
                  <div className="text-[13px] font-medium text-primary">{t("界面语言")}</div>
                  <p className="text-xs text-subtle leading-relaxed">
                    {t("默认跟随操作系统；不支持的系统语言使用英文。当前：{language}", {
                      language: currentLanguageName,
                    })}
                  </p>
                </div>
                <div className="w-full sm:w-56 shrink-0">
                  <Select
                    value={preference}
                    ariaLabel={t("界面语言")}
                    options={[
                      { value: "system", label: t("跟随系统") },
                      { value: "zh-CN", label: "简体中文" },
                      { value: "en-US", label: "English" },
                      { value: "pt-BR", label: "Português (Brasil)" },
                    ]}
                    onValueChange={(value) =>
                      setLocalePreference(value as LocalePreference)
                    }
                  />
                </div>
              </div>
            </SectionCard>

            <SectionCard icon={<Palette className="h-4 w-4" />} title={t("主题")}>
              <div className="grid gap-3 sm:grid-cols-2">
                {themeOptions.map(({ id }) => {
                  const selected = theme === id;
                  const dark = id === "default-dark";
                  return (
                    <button
                      key={id}
                      type="button"
                      aria-pressed={selected}
                      onClick={() => appStore.selectTheme(id)}
                      className={cn(
                        "group flex flex-col gap-3 rounded-[var(--fabric-radius)] p-3 text-left transition-all outline-none",
                        selected
                          ? "bg-[var(--fabric-raised)] shadow-[var(--fabric-edge),var(--fabric-ring)]"
                          : "bg-[var(--fabric-surface)] shadow-[var(--fabric-edge)] hover:bg-[var(--fabric-raised)]",
                      )}
                    >
                      <div
                        aria-hidden="true"
                        className={cn(
                          "flex h-20 w-full overflow-hidden rounded-[10px] border",
                          dark
                            ? "border-white/10 bg-[#111111]"
                            : "border-black/10 bg-[#f7f7f7]",
                        )}
                      >
                        <div
                          className={cn(
                            "flex w-12 shrink-0 flex-col gap-1.5 border-r p-2",
                            dark
                              ? "border-white/8 bg-[#161616]"
                              : "border-black/8 bg-[#fbfbfb]",
                          )}
                        >
                          <div
                            className={cn(
                              "h-2 w-6 rounded-full",
                              dark ? "bg-[#e4e4e4]" : "bg-[#1e1e1e]",
                            )}
                          />
                          <div
                            className={cn(
                              "h-1.5 w-8 rounded-full",
                              dark ? "bg-white/16" : "bg-black/14",
                            )}
                          />
                          <div
                            className={cn(
                              "h-1.5 w-7 rounded-full",
                              dark ? "bg-white/10" : "bg-black/8",
                            )}
                          />
                        </div>
                        <div className="flex flex-1 flex-col gap-2 p-2.5">
                          <div className="flex items-center justify-between">
                            <div
                              className={cn(
                                "h-2 w-16 rounded-full",
                                dark ? "bg-white/24" : "bg-black/20",
                              )}
                            />
                            <div
                              className={cn(
                                "h-2.5 w-8 rounded-full",
                                dark ? "bg-[#e4e4e4]" : "bg-[#1e1e1e]",
                              )}
                            />
                          </div>
                          <div className="grid flex-1 grid-cols-2 gap-1.5">
                            <div
                              className={cn(
                                "rounded-[7px] border",
                                dark
                                  ? "border-white/8 bg-[#202020]"
                                  : "border-black/8 bg-white",
                              )}
                            />
                            <div
                              className={cn(
                                "rounded-[7px] border",
                                dark
                                  ? "border-white/8 bg-[#202020]"
                                  : "border-black/8 bg-white",
                              )}
                            />
                          </div>
                        </div>
                      </div>

                      <div className="flex items-center justify-between gap-2">
                        <div className="flex items-center gap-2 text-[13px] font-medium text-primary">
                          {dark ? (
                            <Moon className="h-3.5 w-3.5 text-secondary" />
                          ) : (
                            <Sun className="h-3.5 w-3.5 text-secondary" />
                          )}
                          <span>{dark ? t("默认暗色") : t("默认亮色")}</span>
                        </div>
                        <span
                          className={cn(
                            "flex h-5 w-5 items-center justify-center rounded-full border transition-colors",
                            selected
                              ? "border-accent bg-accent text-accent-foreground"
                              : "border-border-default bg-surface text-transparent",
                          )}
                        >
                          <Check className="h-3 w-3 stroke-[2.8]" />
                        </span>
                      </div>
                    </button>
                  );
                })}
              </div>
            </SectionCard>

            <AppLifecycleSettingsCard />
          </div>
        )}

        {showData && (
          <div className="space-y-4">
            {showGroupHeaders && (
              <div className="flex items-center gap-2 px-1">
                <span className="text-xs font-semibold uppercase tracking-wider text-subtle">
                  {t("数据与存储")}
                </span>
                <div className="h-px flex-1 bg-border-subtle" />
              </div>
            )}

            <SectionCard icon={<Activity className="h-4 w-4" />} title={t("调用观测")}>
              <div className="flex items-center justify-between gap-4">
                <div className="min-w-0 space-y-0.5">
                  <div className="text-[13px] font-medium text-primary">{t("详细模式")}</div>
                  <p className="text-xs text-subtle leading-relaxed">
                    {t("额外保存完整请求和流响应；默认只保存时间、状态与用量。")}
                  </p>
                </div>
                <Switch
                  ariaLabel={t("详细模式")}
                  checked={detailed}
                  onCheckedChange={(checked) => void appStore.updateDetailed(checked)}
                />
              </div>
            </SectionCard>

            <SectionCard
              icon={<Database className="h-4 w-4" />}
              title={t("存储管理")}
              action={
                <Button
                  variant="danger-ghost"
                  size="sm"
                  onClick={() => {
                    setClearScope("details");
                    setConfirmClear(true);
                  }}
                >
                  <Trash2 className="h-3.5 w-3.5" />
                  <span>{t("清理存储空间")}</span>
                </Button>
              }
            >
              <div className="space-y-4">
                <div className="space-y-3">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <span className="text-[13px] font-medium text-primary">
                      {t("统计数据")}
                    </span>
                    <span className="text-xs text-subtle tabular-nums">
                      {storage
                        ? t("调用记录 {calls} 条 · 追踪记录 {traces} 条 · 数据库 {size}", {
                            calls: storage.call_count,
                            traces: storage.trace_count,
                            size: formatBytes(storage.database_bytes),
                          })
                        : t("计算中…")}
                    </span>
                  </div>

                  {storage && (
                    <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
                      <div className="rounded-lg border border-border-subtle bg-muted/45 px-3.5 py-2.5">
                        <div className="text-[11px] text-subtle">{t("调用记录")}</div>
                        <div className="mt-1 font-mono text-base font-semibold text-primary tabular-nums">
                          {storage.call_count.toLocaleString()}
                        </div>
                      </div>
                      <div className="rounded-lg border border-border-subtle bg-muted/45 px-3.5 py-2.5">
                        <div className="text-[11px] text-subtle">{t("追踪记录")}</div>
                        <div className="mt-1 font-mono text-base font-semibold text-primary tabular-nums">
                          {storage.trace_count.toLocaleString()}
                        </div>
                      </div>
                      <div className="rounded-lg border border-border-subtle bg-muted/45 px-3.5 py-2.5">
                        <div className="text-[11px] text-subtle">{t("数据库体积")}</div>
                        <div className="mt-1 font-mono text-base font-semibold text-primary tabular-nums">
                          {formatBytes(storage.database_bytes)}
                        </div>
                      </div>
                    </div>
                  )}

                  {reclaimableBytes > 0 && (
                    <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-warning/30 bg-warning-soft px-3.5 py-2.5 text-xs text-warning">
                      <div className="flex items-center gap-2">
                        <HardDrive className="h-3.5 w-3.5 shrink-0" />
                        <span>
                          {t("当前存在可回收空间 {size}，可通过清理存储空间释放磁盘占用。", {
                            size: formatBytes(reclaimableBytes),
                          })}
                        </span>
                      </div>
                      <Badge variant="warning" size="sm">
                        {formatBytes(reclaimableBytes)}
                      </Badge>
                    </div>
                  )}
                </div>

                {storage?.models_config_path && (
                  <div className="space-y-1 border-t border-border-subtle pt-4">
                    <div className="text-[13px] font-medium text-primary">
                      {t("模型配置")}
                    </div>
                    <p className="break-all text-xs text-subtle leading-relaxed">
                      {t("已独立保存至 {path}，清理或重建数据库不会影响模型配置。", {
                        path: storage.models_config_path,
                      })}
                    </p>
                  </div>
                )}
              </div>
            </SectionCard>

            <LegacyModelImport>
              {({ busy, previewing, open }) => (
                <SectionCard icon={<Upload className="h-4 w-4" />} title={t("导入")}>
                  <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
                    <div className="min-w-0 space-y-0.5">
                      <div className="text-[13px] font-medium text-primary">
                        {t("旧版配置")}
                      </div>
                      <p className="text-xs text-subtle leading-relaxed">
                        {t("从本机旧版配置读取模型；确认前会显示新增和已存在的模型。")}
                      </p>
                    </div>
                    <Button
                      variant="secondary"
                      size="sm"
                      loading={previewing}
                      disabled={busy}
                      onClick={open}
                      className="self-start sm:self-center"
                    >
                      {previewing ? t("读取中…") : t("查看并导入")}
                    </Button>
                  </div>
                </SectionCard>
              )}
            </LegacyModelImport>
          </div>
        )}
      </div>

      <ConfirmDialog
        open={confirmClear}
        title={clearTitle}
        variant="danger"
        busy={clearing}
        cancelLabel={t("取消")}
        confirmLabel={t("确认清理")}
        onCancel={() => setConfirmClear(false)}
        onConfirm={() => void clearStorage()}
      >
        <div className="space-y-3">
          <FormField label={t("清理范围")}>
            <Select
              value={clearScope}
              ariaLabel={t("清理范围")}
              disabled={clearing}
              options={[
                { value: "details", label: t("仅清理详细记录") },
                { value: "all", label: t("清理全部统计数据") },
              ]}
              onValueChange={(value) => setClearScope(value as StatisticsStorageScope)}
            />
          </FormField>
          <p className="text-xs text-subtle leading-relaxed">{clearDescription}</p>
        </div>
      </ConfirmDialog>
    </PageShell>
  );
}
