import { useCallback, useEffect, useRef, useState } from "react";
import { Check, Copy, ExternalLink, RefreshCw } from "lucide-react";
import {
  api,
  type PluginOAuthBegin,
  type PluginResourceState,
  type PluginRuntimeStatus,
} from "../../shared/api";
import { appStore, useAppStore } from "../../shared/store/appStore";
import { Badge, Button, Modal, Switch } from "../../components/ui";

const accountProviders = [
  {
    pluginId: "dev.cursorbyok.examples.codex-auth",
    providerId: "codex",
    name: "ChatGPT (Codex)",
  },
  {
    pluginId: "dev.cursorbyok.plugins.antigravity-auth",
    providerId: "antigravity",
    name: "Antigravity",
  },
] as const;

const codexVerificationUrl = "https://auth.openai.com/codex/device";

type AccountProvider = (typeof accountProviders)[number];
type AccountAction = "refresh" | "runtime" | "account" | "sync" | "model";
type DeviceLogin =
  | { status: "starting" | "cancelled" | "expired" | "denied" | "failed" | "saved" }
  | { status: "waiting"; device: PluginOAuthBegin & { userCode: string }; retrying: boolean };
type ModelSync = "completed" | "failed" | "failedAfterLogin";

export function CursorAccountProviders() {
  const [selected, setSelected] = useState<AccountProvider | null>(null);
  return (
    <>
      <div className="flex flex-wrap items-center gap-2" role="group" aria-label={t("账号模型")}>
        {accountProviders.map((entry) => (
          <Button key={entry.pluginId} size="sm" onClick={() => setSelected(entry)}>
            {entry.name}
          </Button>
        ))}
      </div>
      {selected && (
        <CursorAccountPanel
          key={selected.pluginId}
          entry={selected}
          onClose={() => setSelected(null)}
        />
      )}
    </>
  );
}

function CursorAccountPanel({
  entry,
  onClose,
}: {
  entry: AccountProvider;
  onClose: () => void;
}) {
  const { plugins } = useAppStore();
  const [runtime, setRuntime] = useState<PluginRuntimeStatus | null>(null);
  const [action, setAction] = useState<AccountAction | null>(null);
  const [actionError, setActionError] = useState<Exclude<AccountAction, "sync"> | null>(null);
  const [catalogReadFailed, setCatalogReadFailed] = useState(false);
  const [login, setLogin] = useState<DeviceLogin | null>(null);
  const [modelSync, setModelSync] = useState<ModelSync | null>(null);
  const [deviceAction, setDeviceAction] = useState<
    "copied" | "copyFailed" | "openFailed" | null
  >(null);
  const currentAction = useRef<AccountAction | null>(null);
  const loginController = useRef<AbortController | null>(null);

  const plugin = plugins.find((item) => item.id === entry.pluginId);
  const provider = plugin?.providers.find((item) => item.id === entry.providerId);
  const resource = plugin?.resources.find((item) => item.type === provider?.resourceType);
  const accounts = resource?.resources ?? [];
  const models = provider?.models ?? [];
  const hasUsableAccount = accounts.some(({ state }) => accountStatus(state) === "ready");
  const hasInvalidAccount = accounts.some(({ state }) => state.status === "invalid");
  const isCodex = entry.providerId === "codex";
  const deviceMethod = isCodex
    ? resource?.add.find(
        (method) => method.type === "oauth2.0" && method.id === "chatgpt-device",
      )
    : undefined;
  const waitingForLogin = login?.status === "starting" || login?.status === "waiting";
  const controlsBusy = action !== null || waitingForLogin;
  const runtimeReady = runtime?.state === "ready";
  const canManage = runtimeReady && !catalogReadFailed && actionError !== "refresh";
  const runtimeInitializing = runtime?.state === "initializing";
  const needsRuntime = runtime?.state === "uninitialized" || runtime?.state === "failed";

  const run = useCallback(async (operation: AccountAction, task: () => Promise<void>) => {
    if (currentAction.current) return;
    currentAction.current = operation;
    setAction(operation);
    setActionError(null);
    try {
      await task();
    } catch {
      if (operation === "sync") setModelSync("failed");
      else setActionError(operation);
    } finally {
      currentAction.current = null;
      setAction(null);
    }
  }, []);

  const refreshCatalog = useCallback(async () => {
    try {
      await appStore.refreshPlugins();
      setCatalogReadFailed(false);
    } catch {
      setCatalogReadFailed(true);
    }
  }, []);

  const refreshStatus = useCallback(
    () =>
      run("refresh", async () => {
        const next = await api.pluginRuntime();
        setRuntime(next);
        if (next.state !== "initializing") await refreshCatalog();
      }),
    [refreshCatalog, run],
  );

  useEffect(() => {
    void refreshStatus();
    setLogin((previous) =>
      previous?.status === "starting" || previous?.status === "waiting"
        ? { status: "cancelled" }
        : previous,
    );
    return () => {
      loginController.current?.abort();
      loginController.current = null;
    };
  }, [refreshStatus]);

  useEffect(() => {
    if (!runtimeInitializing || action || actionError === "refresh") return;
    const timer = window.setTimeout(() => void refreshStatus(), 800);
    return () => window.clearTimeout(timer);
  }, [action, actionError, refreshStatus, runtimeInitializing]);

  const changeRuntime = (initialize: boolean) =>
    run("runtime", async () => {
      const next = await (initialize
        ? api.initializePluginRuntime()
        : api.cancelPluginRuntimeInitialization());
      setRuntime(next);
      if (next.state !== "initializing") await refreshCatalog();
    });

  const cancelLogin = () => {
    loginController.current?.abort();
    loginController.current = null;
    setLogin({ status: "cancelled" });
  };

  const startLogin = async () => {
    if (!deviceMethod || !resource || loginController.current || currentAction.current) return;
    const controller = new AbortController();
    loginController.current = controller;
    const { signal } = controller;
    let deadline: number | undefined;
    setLogin({ status: "starting" });
    setDeviceAction(null);
    setActionError(null);
    try {
      const begun = await api.pluginOAuthBegin(
        entry.pluginId,
        resource.type,
        deviceMethod.id,
        signal,
      );
      if (signal.aborted) return;
      if (
        !begun.userCode ||
        !begun.sessionId ||
        begun.verificationUrl !== codexVerificationUrl ||
        !Number.isFinite(begun.expiresAtMs)
      ) {
        setLogin({ status: "failed" });
        return;
      }
      const device = { ...begun, userCode: begun.userCode };
      const remaining = device.expiresAtMs - Date.now();
      if (remaining <= 0) {
        setLogin({ status: "expired" });
        return;
      }
      deadline = window.setTimeout(() => {
        controller.abort();
        if (loginController.current === controller) {
          loginController.current = null;
          setLogin({ status: "expired" });
        }
      }, remaining);
      setLogin({ status: "waiting", device, retrying: false });
      let interval = device.pollIntervalMs;
      while (!signal.aborted) {
        await waitForPoll(interval, signal);
        if (signal.aborted) return;
        if (Date.now() >= device.expiresAtMs) {
          setLogin({ status: "expired" });
          return;
        }
        const result = await api.pluginOAuthPoll(device.sessionId, signal).catch(() => null);
        if (signal.aborted) return;
        if (!result || result.status === "pending") {
          interval = result?.pollIntervalMs ?? interval;
          setLogin({ status: "waiting", device, retrying: result === null });
          continue;
        }
        window.clearTimeout(deadline);
        if (result.status === "completed") {
          setLogin({ status: "saved" });
          setModelSync(result.modelSyncError ? "failedAfterLogin" : "completed");
          await run("refresh", refreshCatalog);
        } else {
          setLogin({ status: result.status });
        }
        return;
      }
    } catch {
      if (!signal.aborted) setLogin({ status: "failed" });
    } finally {
      window.clearTimeout(deadline);
      if (loginController.current === controller) loginController.current = null;
    }
  };

  const copyCode = async (code: string) => {
    const controller = loginController.current;
    try {
      await api.copyCursorText(code);
      if (loginController.current === controller) setDeviceAction("copied");
    } catch {
      if (loginController.current === controller) setDeviceAction("copyFailed");
    }
  };

  const openVerification = async () => {
    const controller = loginController.current;
    try {
      await api.openExternalUrl(codexVerificationUrl);
    } catch {
      if (loginController.current === controller) setDeviceAction("openFailed");
    }
  };

  const handleClose = () => {
    loginController.current?.abort();
    onClose();
  };

  return (
    <Modal
      open
      onOpenChange={(next) => {
        if (!next) handleClose();
      }}
      title={t("{name} 账号与模型目录", { name: entry.name })}
      size="lg"
      footer={
        <Button variant="ghost" size="sm" onClick={handleClose}>
          {t("关闭")}
        </Button>
      }
    >
      <div className="space-y-4">
        <section className="space-y-2 rounded-xl border border-border-default bg-surface p-4">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="min-w-0" aria-live="polite">
              <div className="text-xs font-semibold text-primary">{t("插件运行时")}</div>
              <div className="mt-0.5 text-xs text-secondary">
                {runtimeLabel(runtime, action === "refresh")}
              </div>
            </div>
            <div className="flex flex-wrap items-center gap-2">
              <Button
                size="xs"
                loading={action === "refresh"}
                disabled={controlsBusy}
                onClick={() => void refreshStatus()}
              >
                {action !== "refresh" && <RefreshCw className="h-3 w-3" />}
                <span>{action === "refresh" ? t("刷新中") : t("刷新状态")}</span>
              </Button>
              {needsRuntime && (
                <Button
                  size="xs"
                  variant="primary"
                  disabled={controlsBusy}
                  onClick={() => void changeRuntime(true)}
                >
                  {t("下载并初始化运行时")}
                </Button>
              )}
              {runtimeInitializing && (
                <Button
                  size="xs"
                  variant="danger-ghost"
                  disabled={controlsBusy}
                  onClick={() => void changeRuntime(false)}
                >
                  {t("取消初始化")}
                </Button>
              )}
            </div>
          </div>
          {catalogReadFailed && (
            <p role="alert" className="text-xs text-danger">
              {t("无法读取账号与模型目录，请刷新状态。")}
            </p>
          )}
          {actionError === "refresh" && (
            <p role="alert" className="text-xs text-danger">
              {t("无法读取插件运行时状态，请刷新状态。")}
            </p>
          )}
          {actionError === "runtime" && (
            <p role="alert" className="text-xs text-danger">
              {t("运行时操作失败，请刷新状态后重试。")}
            </p>
          )}
        </section>

        <section className="space-y-3 rounded-xl border border-border-default bg-surface p-4">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="min-w-0">
              <div className="text-xs font-semibold text-primary">{t("账号")}</div>
              <div className="mt-0.5 text-xs text-secondary">
                {!resource
                  ? t("账号状态暂不可用")
                  : accounts.length === 0
                    ? t("未登录")
                    : t("已保存 {count} 个账号", { count: accounts.length })}
              </div>
            </div>
            {deviceMethod && (
              <Button
                size="xs"
                variant="primary"
                disabled={!canManage || controlsBusy}
                onClick={() => void startLogin()}
              >
                {hasInvalidAccount
                  ? t("重新登录")
                  : accounts.length
                    ? t("添加账号")
                    : t("使用 ChatGPT 登录")}
              </Button>
            )}
          </div>

          {accounts.length > 0 && (
            <div className="divide-y divide-border-subtle rounded-lg border border-border-subtle bg-muted/40">
              {accounts.map((account) => {
                const status = accountStatus(account.state);
                return (
                  <div
                    key={account.id}
                    className="flex items-center justify-between gap-3 px-3 py-2"
                  >
                    <div className="min-w-0">
                      <div className="truncate text-xs font-medium text-primary">
                        {account.displayName}
                      </div>
                      <Badge
                        className="mt-1"
                        variant={
                          status === "ready"
                            ? "success"
                            : status === "cooling"
                              ? "warning"
                              : "danger"
                        }
                      >
                        {accountLabel(account.state)}
                      </Badge>
                    </div>
                    {resource?.canRefresh && (
                      <Button
                        size="xs"
                        disabled={!canManage || controlsBusy}
                        onClick={() =>
                          void run("account", async () => {
                            await api.refreshPluginResource(
                              entry.pluginId,
                              resource.type,
                              account.id,
                            );
                            await refreshCatalog();
                          })
                        }
                      >
                        {t("刷新账号")}
                      </Button>
                    )}
                  </div>
                );
              })}
            </div>
          )}

          {action === "account" && (
            <p role="status" className="text-xs text-secondary">
              {t("刷新中")}
            </p>
          )}
          {actionError === "account" && (
            <p role="alert" className="text-xs text-danger">
              {t("账号刷新失败，请重试。")}
            </p>
          )}
          {!isCodex && (
            <p className="text-xs text-subtle">
              {t("Cloud Code 的公开支持范围尚未核实，首次绑定和重新绑定暂不可用。")}
            </p>
          )}
          {isCodex && runtimeReady && !deviceMethod && (
            <p className="text-xs text-subtle">{t("设备授权入口暂不可用。")}</p>
          )}

          {login && (
            <div className="space-y-2.5 rounded-lg border border-border-default bg-muted/60 p-3">
              <p role="status" className="text-xs text-primary">
                {loginLabel(login)}
              </p>
              {login.status === "waiting" && (
                <>
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="text-xs text-secondary">{t("设备验证码")}</span>
                    <code className="rounded-md border border-border-default bg-surface px-2.5 py-1 font-mono text-xs font-semibold text-primary select-all">
                      {login.device.userCode}
                    </code>
                    <Button size="xs" onClick={() => void copyCode(login.device.userCode)}>
                      {deviceAction === "copied" ? (
                        <Check className="h-3 w-3 text-success" />
                      ) : (
                        <Copy className="h-3 w-3" />
                      )}
                      <span>
                        {deviceAction === "copied" ? t("已复制") : t("复制验证码")}
                      </span>
                    </Button>
                    <Button
                      size="xs"
                      variant="primary"
                      onClick={() => void openVerification()}
                    >
                      <ExternalLink className="h-3 w-3" />
                      <span>{t("打开授权网页")}</span>
                    </Button>
                  </div>
                  {deviceAction === "copyFailed" && (
                    <p role="alert" className="text-xs text-danger">
                      {t("无法复制设备验证码，可以手动选中并复制。")}
                    </p>
                  )}
                  {deviceAction === "openFailed" && (
                    <p role="alert" className="text-xs text-danger">
                      {t("无法打开授权网页，请重试。")}
                    </p>
                  )}
                </>
              )}
              {waitingForLogin && (
                <div>
                  <Button size="xs" variant="ghost" onClick={cancelLogin}>
                    {t("取消等待")}
                  </Button>
                </div>
              )}
            </div>
          )}
        </section>

        <section className="space-y-3 rounded-xl border border-border-default bg-surface p-4">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="min-w-0">
              <div className="text-xs font-semibold text-primary">{t("模型目录")}</div>
              <div className="mt-0.5 text-xs text-secondary">
                {!provider?.hasModels
                  ? t("模型目录暂不可用")
                  : models.length === 0
                    ? t("尚未同步模型")
                    : t("已启用 {enabled} / {total} 个模型", {
                        enabled: models.filter((model) => model.enabled).length,
                        total: models.length,
                      })}
              </div>
            </div>
            {provider?.hasModels && (
              <Button
                size="xs"
                loading={action === "sync"}
                disabled={!canManage || !hasUsableAccount || controlsBusy}
                onClick={() =>
                  void run("sync", async () => {
                    setModelSync(null);
                    await api.syncPluginModels(entry.pluginId, provider.id);
                    setModelSync("completed");
                    await refreshCatalog();
                  })
                }
              >
                {action === "sync" ? t("正在同步模型") : t("同步模型")}
              </Button>
            )}
          </div>
          {provider?.hasModels && !hasUsableAccount && (
            <p className="text-xs text-subtle">{t("同步模型需要可用账号。")}</p>
          )}
          {!isCodex && provider?.hasModels && (
            <p className="text-xs text-subtle">
              {t("已有目录可能包含插件的内置模型列表，Cloud Code 调用权限需单独验证。")}
            </p>
          )}
          {modelSync && (
            <p
              role={modelSync === "completed" ? "status" : "alert"}
              className={
                modelSync === "completed" ? "text-xs text-success" : "text-xs text-danger"
              }
            >
              {modelSyncLabel(modelSync)}
            </p>
          )}
          {actionError === "model" && (
            <p role="alert" className="text-xs text-danger">
              {t("无法更新模型启用状态，请重试。")}
            </p>
          )}
          {models.length > 0 && (
            <div className="divide-y divide-border-subtle rounded-lg border border-border-subtle bg-muted/40">
              {models.map((model) => (
                <div
                  key={model.id}
                  className="flex items-center justify-between gap-3 px-3 py-2"
                >
                  <div className="min-w-0">
                    <div className="truncate text-xs font-medium text-primary">
                      {model.displayName}
                    </div>
                    <div className="truncate font-mono text-[11px] text-secondary">
                      {model.modelId}
                    </div>
                  </div>
                  <Switch
                    size="sm"
                    checked={model.enabled}
                    disabled={!canManage || controlsBusy}
                    ariaLabel={t("启用 {model}", { model: model.displayName })}
                    onCheckedChange={(enabled) =>
                      void run("model", async () => {
                        await api.setPluginModelEnabled(
                          entry.pluginId,
                          model.providerId,
                          model.modelId,
                          enabled,
                        );
                        await refreshCatalog();
                      })
                    }
                  />
                </div>
              ))}
            </div>
          )}
        </section>
      </div>
    </Modal>
  );
}

function waitForPoll(interval: number, signal: AbortSignal) {
  return new Promise<void>((resolve) => {
    const finish = () => {
      window.clearTimeout(timer);
      signal.removeEventListener("abort", finish);
      resolve();
    };
    const timer = window.setTimeout(
      finish,
      Number.isFinite(interval) ? Math.max(1000, interval) : 1000,
    );
    signal.addEventListener("abort", finish, { once: true });
  });
}

function runtimeLabel(runtime: PluginRuntimeStatus | null, refreshing: boolean) {
  switch (runtime?.state) {
    case "uninitialized":
      return t("尚未初始化插件运行时");
    case "initializing":
      return t("正在初始化插件运行时");
    case "ready":
      return t("插件运行时已就绪");
    case "failed":
      return t("插件运行时初始化失败");
    case "unsupported":
      return t("当前环境不支持插件运行时");
    default:
      return refreshing ? t("正在检查插件运行时") : t("插件运行时状态未知");
  }
}

function accountStatus(state: PluginResourceState) {
  return state.status === "cooling" &&
    state.retryAtMs != null &&
    state.retryAtMs <= Date.now()
    ? "ready"
    : state.status;
}

function accountLabel(state: PluginResourceState) {
  switch (accountStatus(state)) {
    case "ready":
      return t("账号可用");
    case "cooling":
      return t("账号冷却中");
    case "invalid":
      return t("账号授权已失效");
  }
}

function loginLabel(login: DeviceLogin) {
  switch (login.status) {
    case "starting":
      return t("正在申请设备验证码");
    case "waiting":
      return login.retrying
        ? t("暂时无法查询授权状态，将自动重试。")
        : t("在授权网页输入设备验证码后，等待授权结果。");
    case "cancelled":
      return t("已停止等待授权。如果刚完成网页授权，可以刷新账号状态。");
    case "expired":
      return t("设备验证码已过期，请重新登录。");
    case "denied":
      return t("设备授权被拒绝，请重新登录。");
    case "failed":
      return t("设备授权失败，请重新登录。");
    case "saved":
      return t("登录成功，账号已保存。");
  }
}

function modelSyncLabel(state: ModelSync) {
  switch (state) {
    case "completed":
      return t("模型目录已同步。");
    case "failed":
      return t("模型同步失败，请重试。");
    case "failedAfterLogin":
      return t("账号已保存，模型同步失败。可以单独重试同步。");
  }
}
