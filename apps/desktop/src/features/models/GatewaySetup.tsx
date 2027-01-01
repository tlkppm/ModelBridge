import { useEffect, useRef, useState } from "react";
import { useNavigate } from "react-router-dom";
import { BrandIcon, Button, FormField, Input, Modal, SecretInput, notify } from "../../components/ui";
import { api } from "../../shared/api";
import gatewayIntro from "../../shared/assets/gateway-intro.webp";
import gatewayWelcome from "../../shared/assets/gateway-welcome.webp";
import { cn } from "../../shared/lib/cn";

const downloads = {
  CPAMC: "https://github.com/router-for-me/CLIProxyAPI/releases/latest",
  Magpie: "https://github.com/yetone/magpie/releases/latest",
};

type Gateway = keyof typeof downloads;

function gatewayAddress(value: string) {
  const address = value.trim();
  if (!/^https?:\/\//i.test(address) || /[\s?#\\]/.test(address)) return null;
  try {
    const url = new URL(address);
    if (url.username || url.password || /\/management(?:\.html|\/|$)/i.test(url.pathname)) {
      return null;
    }
    return url.href.replace(/\/+$/, "");
  } catch {
    return null;
  }
}

export function GatewaySetup({ onChanged, disabled }: {
  onChanged?: () => void | Promise<void>;
  disabled?: boolean;
}) {
  const navigate = useNavigate();
  const check = useRef<ReturnType<typeof api.gatewaySetup> | null>(null);
  const [step, setStep] = useState<"closed" | "welcome" | "setup">("closed");
  const [suggestGateway, setSuggestGateway] = useState(false);
  const welcome = step === "welcome";
  const [gateway, setGateway] = useState<Gateway>("CPAMC");
  const [remote, setRemote] = useState(false);
  const [address, setAddress] = useState("");
  const [key, setKey] = useState("");
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    if (onChanged) return;
    let active = true;
    const showWhenVisible = () => {
      if (document.visibilityState !== "visible") return;
      document.removeEventListener("visibilitychange", showWhenVisible);
      check.current ??= api.gatewaySetup();
      void check.current.then((status) => {
        if (!active || !status.first_visit) return;
        setSuggestGateway(status.suggest_gateway);
        setStep("welcome");
      }, () => {
        if (active) notify.warning(t("无法检查网关，可在供应商连接中手动设置。"));
      });
    };
    document.addEventListener("visibilitychange", showWhenVisible);
    showWhenVisible();
    return () => {
      active = false;
      document.removeEventListener("visibilitychange", showWhenVisible);
    };
  }, [onChanged]);

  const close = () => {
    setStep("closed");
    setRemote(false);
    setAddress("");
    setKey("");
    setFailed(false);
  };
  const baseUrl = gatewayAddress(address);
  const submit = async () => {
    if (busy || (remote && (!baseUrl || !key.trim()))) return;
    setBusy(true);
    setFailed(false);
    try {
      if (!remote) {
        await api.openExternalUrl(downloads[gateway]);
      } else if (baseUrl) {
        await api.createProvider({
          name: gateway,
          type: "openai",
          base_url: baseUrl,
          use_full_url: false,
          api_key: key.trim(),
          custom_headers_enabled: false,
          custom_headers: {},
        });
      }
    } catch {
      setFailed(true);
      return;
    } finally {
      setBusy(false);
    }
    close();
    if (remote) {
      notify.success(t("已保存网关连接，添加模型时可以选择该供应商。"));
      if (onChanged) await onChanged();
      else navigate("/harness/cursor");
    }
  };

  return (
    <>
      {onChanged && (
        <Button variant="ghost" size="sm" disabled={disabled} onClick={() => setStep("setup")}>
          {t("接入网关")}
        </Button>
      )}
      {step !== "closed" && (
        <Modal
          open
          title={welcome ? t("欢迎使用 PrismGate") : t("接入模型网关")}
          description={welcome
            ? t("在 Grok Build 中使用自己的模型，保留原生对话、图片和工具卡片。")
            : onChanged
              ? t("选择本机安装或连接已部署的服务器。")
              : t("未检测到 CPAMC 或 Magpie。可以安装其中一个，也可以使用远程网关。直接使用模型 API 时可跳过。")}
          onOpenChange={(next) => { if (!next && !busy) close(); }}
          preventClose={busy}
          footer={
            <>
              <Button variant="ghost" size="sm" disabled={busy} onClick={close}>
                {onChanged ? t("取消") : t("跳过")}
              </Button>
              {welcome ? (
                <>
                  <Button variant={suggestGateway ? "secondary" : "primary"} size="sm"
                    onClick={() => { close(); navigate("/harness/cursor"); }}>
                    {t("去配置模型")}
                  </Button>
                  {suggestGateway && (
                    <Button variant="primary" size="sm" onClick={() => setStep("setup")}>
                      {t("接入网关")}
                    </Button>
                  )}
                </>
              ) : (
                <Button variant="primary" size="sm" loading={busy}
                  disabled={remote && (!baseUrl || !key.trim())} onClick={() => void submit()}>
                  {remote ? t("保存连接") : t("打开官方下载页")}
                </Button>
              )}
            </>
          }
        >
          {!remote && (
            <img
              src={welcome ? gatewayWelcome : gatewayIntro}
              width={1200}
              height={400}
              alt=""
              draggable={false}
              className="mb-4 block h-auto max-h-[22vh] w-full rounded-xl object-cover"
            />
          )}
          {welcome ? <GatewayIntroduction suggestGateway={suggestGateway} /> : <div className="space-y-4">
            <div className="grid grid-cols-2 gap-1 rounded-xl border border-border-subtle bg-muted p-1">
              {[false, true].map((mode) => (
                <button key={String(mode)} type="button" aria-pressed={mode === remote} disabled={busy}
                  className={cn("rounded-lg px-3 py-2 text-xs font-medium transition-colors", mode === remote ? "bg-surface text-accent shadow-sm" : "text-secondary hover:text-primary")}
                  onClick={() => { setRemote(mode); setFailed(false); }}>
                  {mode ? t("已有远程网关") : t("在本机安装")}
                </button>
              ))}
            </div>
            <div className="grid grid-cols-2 gap-3">
              {(["CPAMC", "Magpie"] as const).map((name) => (
                <button key={name} type="button" aria-pressed={gateway === name} disabled={busy}
                  onClick={() => { if (name !== gateway) { setGateway(name); setKey(""); setAddress(""); setFailed(false); } }}
                  className={cn(
                    "flex items-center gap-3 rounded-xl border px-4 py-3 text-left transition-colors",
                    gateway === name ? "border-accent bg-accent-soft" : "border-border-default bg-surface hover:bg-hover",
                  )}
                >
                  <BrandIcon brand={name === "CPAMC" ? "cpamc" : "magpie"} size="lg" className="h-8 w-8" />
                  <span className="min-w-0">
                    <span className="block text-sm font-semibold text-primary">{name}</span>
                    <span className="mt-0.5 block text-xs text-secondary">
                      {name === "CPAMC" ? "CLIProxyAPI" : t("多账号网关")}
                    </span>
                  </span>
                </button>
              ))}
            </div>
            {remote ? (
              <>
                <FormField label={t("服务器地址")} htmlFor="gateway-url" required
                  hint={t("填写网关根地址或以 /v1 结尾的地址。推荐使用 HTTPS。")}
                  error={address.trim() && !baseUrl ? t("请填写有效的 HTTP 或 HTTPS 接口地址，不含账号、查询参数或管理页面。") : undefined}>
                  <Input id="gateway-url" type="url" mono autoComplete="off" disabled={busy} value={address}
                    placeholder="https://gateway.example.com/v1" onChange={(event) => { setAddress(event.target.value); setFailed(false); }} />
                </FormField>
                <FormField label="API Key" htmlFor="gateway-key" required hint={t("请使用模型调用密钥，勿填写管理密钥。") }>
                  <SecretInput id="gateway-key" autoComplete="off" disabled={busy} value={key}
                    onChange={(event) => { setKey(event.target.value); setFailed(false); }} />
                </FormField>
                {baseUrl?.startsWith("http:") && <p className="text-xs text-warning">{t("HTTP 会明文传输密钥，仅在可信网络中使用。")}</p>}
              </>
            ) : (
              <p className="text-xs leading-relaxed text-secondary">
                {gateway === "CPAMC"
                  ? t("CPAMC 是 CLIProxyAPI 的管理面板。请下载并启动 CLIProxyAPI，然后在 Grok Build 配置页刷新供应商连接。")
                  : t("请下载并启动 Magpie，然后在 Grok Build 配置页刷新供应商连接。")}
              </p>
            )}
            {failed && <p role="alert" className="text-xs text-danger">{remote ? t("保存连接失败，请检查地址和密钥。") : t("无法打开官方下载页，请稍后重试。")}</p>}
          </div>}
        </Modal>
      )}
    </>
  );
}

function GatewayIntroduction({ suggestGateway }: { suggestGateway: boolean }) {
  const topics = [
    {
      title: t("连接模型"),
      detail: suggestGateway
        ? t("本机未检测到 CPAMC 或 Magpie。你可以直接配置模型 API，也可以接入本机或远程网关。")
        : t("在 Grok Build 配置页选择已有的供应商连接，或填写自己的模型 API 地址和密钥。"),
    },
    {
      title: t("接管 Grok Build"),
      detail: t("按提示初始化本地证书，添加模型并开启接管。回到 Grok Build 即可选择新模型。"),
    },
    {
      title: t("查看用量"),
      detail: t("在「数据概览」查看用量和预估费用，在「调用详细」排查请求失败的原因。"),
    },
  ];
  return (
    <dl className="divide-y divide-border-subtle">
      {topics.map(({ title, detail }) => (
        <div key={title} className="py-3 first:pt-0 last:pb-0">
          <dt className="text-[13px] font-semibold text-primary">{title}</dt>
          <dd className="mt-1 text-xs leading-relaxed text-secondary">{detail}</dd>
        </div>
      ))}
    </dl>
  );
}
