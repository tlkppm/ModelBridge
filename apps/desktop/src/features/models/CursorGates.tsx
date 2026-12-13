import { createContext, useContext, useState, type ReactNode } from "react";
import {
  Check,
  Copy,
  Download,
  Plus,
  RefreshCw,
  ShieldAlert,
  ShieldCheck,
  Terminal,
} from "lucide-react";
import { api } from "../../shared/api";
import { useAppStore } from "../../shared/store/appStore";
import { Badge, BrandIcon, Button, Card, notify } from "../../components/ui";

const CaReady = createContext(false);
const ModelsReady = createContext(false);

export function CursorCaProvider({ children }: { children: ReactNode }) {
  const { cursorHarness } = useAppStore();
  return <CaReady.Provider value={cursorHarness?.ca === "ready"}>{children}</CaReady.Provider>;
}

export function CursorCaGate({
  busy,
  waitingForRefresh,
  onInitialize,
  onRefresh,
  onOpenTerminal,
  children,
}: {
  busy: boolean;
  waitingForRefresh: boolean;
  onInitialize: () => void;
  onRefresh: () => void;
  onOpenTerminal?: (command: string) => void;
  children: ReactNode;
}) {
  const ready = useContext(CaReady);
  const { cursorHarness } = useAppStore();
  const [copied, setCopied] = useState(false);

  if (ready) return children;

  const untrusted = cursorHarness?.ca === "untrusted";
  const invalid = cursorHarness?.ca === "invalid";
  const installCommand = cursorHarness?.ca_install_command ?? null;

  const copyCommand = () => {
    if (!installCommand) return;
    void api
      .copyCursorText(installCommand)
      .then(() => {
        setCopied(true);
        notify.success(t("安装命令已复制到剪贴板"));
        window.setTimeout(() => setCopied(false), 1800);
      })
      .catch((cause) => {
        notify.error(
          t("复制安装命令失败，请手动复制：{error}", {
            error: cause instanceof Error ? cause.message : String(cause),
          }),
          5000,
        );
      });
  };

  return (
    <Card className="mx-auto my-6 max-w-2xl border-dashed bg-surface/80 p-8 text-center">
      <div className="mx-auto flex h-12 w-12 items-center justify-center rounded-2xl border border-warning/25 bg-warning-soft text-warning">
        {untrusted ? <ShieldCheck className="h-6 w-6" /> : <ShieldAlert className="h-6 w-6" />}
      </div>
      <div className="mt-4 flex justify-center">
        <Badge variant="warning">
          {untrusted
            ? t("等待系统信任")
            : invalid
              ? t("证书无效")
              : t("需要初始化")}
        </Badge>
      </div>
      <h2 className="mt-3 text-base font-semibold text-primary">
        {untrusted
          ? t("需要在系统中信任本地 CA")
          : invalid
            ? t("本地 CA 证书无效，需要重新初始化")
            : t("需要先初始化本地 CA")}
      </h2>
      <p className="mx-auto mt-2 max-w-lg text-xs leading-relaxed text-secondary">
        {untrusted
          ? t("请在终端中执行下方授权命令并按提示输入密码，完成后点击刷新状态。")
          : t("CA 仅保存在本机，用于安全解析 Grok Build 的 HTTPS 请求。完成初始化后即可管理模型与开启接管。")}
      </p>

      {untrusted && installCommand && (
        <div className="mt-5 overflow-hidden rounded-xl border border-border-default bg-muted text-left">
          <div className="flex items-center justify-between gap-2 border-b border-border-subtle px-3.5 py-2">
            <span className="text-[11px] font-medium text-secondary">{t("证书安装命令")}</span>
            <Button variant="ghost" size="xs" onClick={copyCommand}>
              {copied ? (
                <Check className="h-3.5 w-3.5 text-success" />
              ) : (
                <Copy className="h-3.5 w-3.5" />
              )}
              <span>{copied ? t("已复制") : t("复制命令")}</span>
            </Button>
          </div>
          <pre className="m-0 overflow-x-auto p-3.5 font-mono text-xs leading-relaxed text-primary select-all">
            {installCommand}
          </pre>
        </div>
      )}

      <div className="mt-6 flex flex-wrap items-center justify-center gap-2.5">
        {waitingForRefresh ? (
          <>
            <Button variant="primary" size="md" loading={busy} onClick={onRefresh}>
              <RefreshCw className="h-3.5 w-3.5" />
              <span>{t("我已初始化，刷新")}</span>
            </Button>
            {untrusted && installCommand && onOpenTerminal ? (
              <Button
                variant="default"
                size="md"
                disabled={busy}
                onClick={() => onOpenTerminal(installCommand)}
              >
                <Terminal className="h-3.5 w-3.5" />
                <span>{t("重新打开终端")}</span>
              </Button>
            ) : (
              <Button variant="default" size="md" disabled={busy} onClick={onInitialize}>
                <span>{untrusted ? t("重新生成安装命令") : t("重新初始化 CA")}</span>
              </Button>
            )}
          </>
        ) : untrusted && installCommand && onOpenTerminal ? (
          <>
            <Button
              variant="primary"
              size="md"
              disabled={busy}
              onClick={() => onOpenTerminal(installCommand)}
            >
              <Terminal className="h-3.5 w-3.5" />
              <span>{t("打开终端安装 CA")}</span>
            </Button>
            <Button variant="default" size="md" onClick={copyCommand}>
              <Copy className="h-3.5 w-3.5" />
              <span>{t("复制命令")}</span>
            </Button>
            <Button variant="ghost" size="md" loading={busy} onClick={onRefresh}>
              <RefreshCw className="h-3.5 w-3.5" />
              <span>{t("刷新状态")}</span>
            </Button>
          </>
        ) : (
          <Button variant="primary" size="md" loading={busy} onClick={onInitialize}>
            {untrusted ? (
              <Terminal className="h-3.5 w-3.5" />
            ) : (
              <ShieldCheck className="h-3.5 w-3.5" />
            )}
            <span>{untrusted ? t("打开终端安装 CA") : t("初始化 CA")}</span>
          </Button>
        )}
      </div>
    </Card>
  );
}

export function CursorModelProvider({ children }: { children: ReactNode }) {
  const { models, plugins } = useAppStore();
  const hasConfiguredPlugin = plugins.some((plugin) =>
    plugin.providers.some((provider) => provider.configured),
  );
  return (
    <ModelsReady.Provider value={models.length > 0 || hasConfiguredPlugin}>
      {children}
    </ModelsReady.Provider>
  );
}

export function CursorModelGate({
  busy,
  previewingImport,
  onAdd,
  onImport,
  children,
}: {
  busy: boolean;
  previewingImport: boolean;
  onAdd: () => void;
  onImport: () => void;
  children: ReactNode;
}) {
  const ready = useContext(ModelsReady);
  const { cursorHarness } = useAppStore();

  if (ready) return children;

  const takenOver = cursorHarness?.settings_applied ?? false;

  return (
    <Card className="border-dashed bg-surface/65 px-8 py-14 text-center">
      <div className="mx-auto flex h-12 w-12 items-center justify-center rounded-2xl border border-accent/25 bg-accent-soft text-accent">
        <BrandIcon brand="cursor" size="lg" />
      </div>
      <h3 className="mt-4 text-sm font-semibold text-primary">
        {t("还没有可供 Grok Build 使用的模型")}
      </h3>
      <p className="mx-auto mt-1.5 max-w-md text-xs leading-relaxed text-secondary">
        {takenOver
          ? t("Grok Build 接管已生效，添加模型配置或导入旧版配置后即可使用 BYOK 模型。")
          : t("本地 CA 已就绪，添加模型配置或导入旧版配置后，即可在顶部开启 Grok Build 接管。")}
      </p>
      <div className="mt-5 flex flex-wrap items-center justify-center gap-2.5">
        <Button variant="primary" size="md" disabled={busy} onClick={onAdd}>
          <Plus className="h-4 w-4" />
          <span>{t("添加模型")}</span>
        </Button>
        <Button
          variant="default"
          size="md"
          disabled={busy && !previewingImport}
          loading={previewingImport}
          onClick={onImport}
        >
          {!previewingImport && <Download className="h-3.5 w-3.5" />}
          <span>{previewingImport ? t("读取中") : t("导入旧版配置")}</span>
        </Button>
      </div>
    </Card>
  );
}
