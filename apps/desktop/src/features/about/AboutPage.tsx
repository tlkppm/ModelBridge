import { useEffect, useRef, useState } from "react";
import { Check, Copy, ExternalLink, FolderGit2, ShieldAlert, Users } from "lucide-react";
import appIcon from "../../../src-tauri/icons/128x128.png";
import { Badge, Button, Card, SectionCard, notify } from "../../components/ui";
import { fabricKitLicense } from "../../components/fabricui/license";
import { useI18n } from "../../i18n/store";
import { api, type ProviderConnection } from "../../shared/api";
import { currentAppVersion } from "../../shared/native/appLifecycle";
import { PageShell } from "../../shell/PageShell";

const REPOSITORY_URL = "https://github.com/tlkppm/ModelBridge";
const QQ_GROUP_NUMBER = "554549065";

function errorText(cause: unknown) {
  return cause instanceof Error ? cause.message : String(cause);
}

async function copyText(text: string) {
  try {
    await api.copyCursorText(text);
    return;
  } catch (cause) {
    if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(text);
      return;
    }
    throw cause;
  }
}

export function AboutPage() {
  useI18n();
  const [version, setVersion] = useState<string | null>(null);
  const [versionFailed, setVersionFailed] = useState(false);
  const [copiedGroup, setCopiedGroup] = useState(false);
  const [copiedInfo, setCopiedInfo] = useState(false);
  const copyTimerRef = useRef<number | null>(null);
  const infoTimerRef = useRef<number | null>(null);

  useEffect(() => {
    let disposed = false;
    void currentAppVersion()
      .then((next) => {
        if (!disposed) setVersion(next);
      })
      .catch((cause) => {
        if (disposed) return;
        setVersionFailed(true);
        notify.error(t("读取版本失败：{error}", { error: errorText(cause) }));
      });
    return () => {
      disposed = true;
      if (copyTimerRef.current !== null) window.clearTimeout(copyTimerRef.current);
      if (infoTimerRef.current !== null) window.clearTimeout(infoTimerRef.current);
    };
  }, []);

  const copyGatewayInfo = async () => {
    try {
      const [harness, ports, runtime, providers] = await Promise.all([
        api.cursorHarness().catch(() => null),
        api.ports().catch(() => null),
        api.cursorRuntimeSettings().catch(() => null),
        api.providers().catch(() => [] as ProviderConnection[]),
      ]);
      const lines = [
        `Gateway: PrismGate ${version ? `v${version}` : "unknown"}`,
        `Platform: ${harness?.platform ?? (typeof navigator !== "undefined" ? navigator.platform : "unknown")}`,
        `Grok Build Takeover: ${harness?.settings_applied ? "enabled" : "disabled"}`,
        `Native Agent Loop (RunInference): ${runtime?.local_loop_enabled ? "enabled" : "disabled"}`,
        `Service Port: ${ports?.service_port ?? "unknown"}`,
        `Proxy URL: ${harness?.proxy_url ?? (ports?.proxy_port ? `http://127.0.0.1:${ports.proxy_port}` : "unknown")}`,
        `Models: ${harness?.enabled_models ?? 0}/${harness?.configured_models ?? 0}`,
        `Providers: ${providers.length > 0 ? providers.map((p) => `${p.name} (${p.type}, ${p.base_url})`).join("; ") : "none"}`,
      ];
      await copyText(lines.join("\n"));
      setCopiedInfo(true);
      notify.success(t("网关信息已复制"));
      if (infoTimerRef.current !== null) window.clearTimeout(infoTimerRef.current);
      infoTimerRef.current = window.setTimeout(() => {
        setCopiedInfo(false);
        infoTimerRef.current = null;
      }, 1_500);
    } catch (cause) {
      notify.error(t("复制网关信息失败：{error}", { error: errorText(cause) }));
    }
  };

  const openRepository = () => {
    void api.openExternalUrl(REPOSITORY_URL).catch((cause) => {
      notify.error(t("打开仓库失败：{error}", { error: errorText(cause) }));
    });
  };

  const copyGroupNumber = async () => {
    try {
      await copyText(QQ_GROUP_NUMBER);
      setCopiedGroup(true);
      notify.success(t("群号已复制"));
      if (copyTimerRef.current !== null) window.clearTimeout(copyTimerRef.current);
      copyTimerRef.current = window.setTimeout(() => {
        setCopiedGroup(false);
        copyTimerRef.current = null;
      }, 1_500);
    } catch (cause) {
      notify.error(t("复制群号失败：{error}", { error: errorText(cause) }));
    }
  };

  const versionText = version
    ? t("当前版本 {version}", { version })
    : versionFailed
      ? t("版本不可用")
      : t("正在读取版本");

  return (
    <PageShell title={t("关于")} maxWidth="lg">
      <div className="space-y-5">
        <Card className="relative overflow-hidden border-border-default bg-gradient-to-br from-accent/10 via-surface to-surface p-6">
          <div className="flex flex-wrap items-center justify-between gap-4 min-w-0">
            <div className="flex items-center gap-4 min-w-0">
              <div className="flex h-16 w-16 shrink-0 items-center justify-center rounded-2xl border border-border-default bg-elevated p-2 shadow-[var(--shadow-md)]">
                <img
                  src={appIcon}
                  alt="PrismGate"
                  className="h-full w-full rounded-xl object-contain"
                />
              </div>
              <div className="min-w-0 space-y-1.5">
                <div className="flex flex-wrap items-center gap-2.5">
                  <h2 className="text-xl font-semibold tracking-tight text-primary">
                    PrismGate
                  </h2>
                  <Badge variant={versionFailed ? "danger" : "accent"} size="md">
                    {version ? `v${version}` : versionText}
                  </Badge>
                </div>
                <p className="text-xs text-secondary">{versionText}</p>
                <p className="text-[13px] text-secondary leading-relaxed">
                  {t("连接 Grok Build 与自定义模型服务的桌面网关。")}
                </p>
              </div>
            </div>
            <Button
              variant="secondary"
              size="sm"
              onClick={() => void copyGatewayInfo()}
            >
              {copiedInfo ? (
                <Check className="h-3.5 w-3.5 text-success" />
              ) : (
                <Copy className="h-3.5 w-3.5" />
              )}
              <span>{t("复制网关信息")}</span>
            </Button>
          </div>
        </Card>

        <SectionCard
          icon={<FolderGit2 className="h-4 w-4" />}
          title={t("项目仓库")}
          action={
            <Button variant="secondary" size="sm" onClick={openRepository}>
              <ExternalLink className="h-3.5 w-3.5" />
              <span>{t("打开仓库")}</span>
            </Button>
          }
        >
          <div className="space-y-3">
            <div className="flex flex-col gap-2 rounded-lg border border-border-subtle bg-muted/50 px-3.5 py-2.5 sm:flex-row sm:items-center sm:justify-between">
              <span className="text-[13px] font-semibold text-primary">
                tlkppm/ModelBridge
              </span>
              <code className="break-all font-mono text-xs text-secondary select-all">
                {REPOSITORY_URL}
              </code>
            </div>
            <p className="text-xs text-subtle leading-relaxed">
              {t("本项目基于 cursor-byok 独立维护，保留原始版权与 MIT 许可证。")}
            </p>
            <details className="text-xs text-subtle">
              <summary className="cursor-pointer">Fabric Kit (MIT)</summary>
              <pre className="mt-2 whitespace-pre-wrap select-text">{fabricKitLicense}</pre>
            </details>
          </div>
        </SectionCard>

        <SectionCard
          icon={<Users className="h-4 w-4" />}
          title={t("中国大陆交流频道")}
          action={
            <Button
              variant="secondary"
              size="sm"
              onClick={() => void copyGroupNumber()}
            >
              {copiedGroup ? (
                <Check className="h-3.5 w-3.5 text-success" />
              ) : (
                <Copy className="h-3.5 w-3.5" />
              )}
              <span>{t("复制群号")}</span>
            </Button>
          }
        >
          <div className="space-y-4">
            <div className="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-border-subtle bg-muted/50 px-4 py-3">
              <div className="space-y-0.5">
                <div className="text-[13px] font-semibold text-primary">
                  Plus/Pro 分享群
                </div>
                <div className="text-xs text-subtle">{t("QQ 群号")}</div>
              </div>
              <code className="rounded-lg border border-border-default bg-surface px-3 py-1.5 font-mono text-sm font-semibold tracking-wider text-primary tabular-nums select-all">
                {QQ_GROUP_NUMBER}
              </code>
            </div>

            <div className="space-y-1.5 text-xs text-secondary leading-relaxed">
              <p>{t("面向中国大陆用户，交流模型接入、使用体验与版本反馈。")}</p>
              <p>{t("在 QQ 中搜索群号申请加入，入群以群设置和审核为准。")}</p>
            </div>

            <div className="flex items-start gap-2 rounded-lg border border-warning/25 bg-warning-soft px-3.5 py-2.5 text-xs text-warning">
              <ShieldAlert className="mt-0.5 h-4 w-4 shrink-0" />
              <span>{t("请勿分享密钥、验证码或私密对话内容。")}</span>
            </div>
          </div>
        </SectionCard>
      </div>
    </PageShell>
  );
}
