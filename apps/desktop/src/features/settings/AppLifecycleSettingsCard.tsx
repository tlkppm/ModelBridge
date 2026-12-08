import { useEffect, useState } from "react";
import { AppWindow, Download, RefreshCw } from "lucide-react";
import {
  Badge,
  Button,
  SectionCard,
  Switch,
  notify,
} from "../../components/ui";
import {
  currentAppVersion,
  hasDockVisibilitySetting,
  hasNativeAppLifecycle,
  readAutostart,
  readDesktopSettings,
  writeAutostart,
  writeDockIconVisibility,
  writeSilentStart,
} from "../../shared/native/appLifecycle";
import { updateStore, useUpdateStore } from "../../shared/store/updateStore";

function errorText(cause: unknown) {
  return cause instanceof Error ? cause.message : String(cause);
}

export function AppLifecycleSettingsCard() {
  const native = hasNativeAppLifecycle();
  const dockVisibilitySetting = hasDockVisibilitySetting();
  const { availableVersion, checking, installing } = useUpdateStore();
  const [version, setVersion] = useState("…");
  const [autostart, setAutostart] = useState(false);
  const [loadingAutostart, setLoadingAutostart] = useState(native);
  const [silentStart, setSilentStart] = useState(false);
  const [dockIconVisible, setDockIconVisible] = useState(true);
  const [loadingDesktopSettings, setLoadingDesktopSettings] = useState(native);

  useEffect(() => {
    let disposed = false;
    void currentAppVersion().then((next) => {
      if (!disposed) setVersion(next);
    });
    if (native) {
      void readAutostart()
        .then((enabled) => {
          if (!disposed) setAutostart(enabled);
        })
        .catch((cause) => notify.error(errorText(cause)))
        .finally(() => {
          if (!disposed) setLoadingAutostart(false);
        });
      void readDesktopSettings()
        .then((settings) => {
          if (disposed) return;
          setSilentStart(settings.silent_start);
          setDockIconVisible(settings.show_dock_icon);
        })
        .catch(() => {})
        .finally(() => {
          if (!disposed) setLoadingDesktopSettings(false);
        });
    }
    return () => {
      disposed = true;
    };
  }, [native]);

  const toggleAutostart = async (enabled: boolean) => {
    try {
      setLoadingAutostart(true);
      await writeAutostart(enabled);
      setAutostart(await readAutostart());
      notify.success(enabled ? t("已开启开机启动") : t("已关闭开机启动"));
    } catch (cause) {
      notify.error(errorText(cause));
    } finally {
      setLoadingAutostart(false);
    }
  };

  const toggleSilentStart = async (enabled: boolean) => {
    try {
      setLoadingDesktopSettings(true);
      await writeSilentStart(enabled);
      setSilentStart(enabled);
      notify.success(enabled ? t("已开启静默启动") : t("已关闭静默启动"));
    } catch (cause) {
      notify.error(errorText(cause));
    } finally {
      setLoadingDesktopSettings(false);
    }
  };

  const toggleDockIcon = async (visible: boolean) => {
    try {
      setLoadingDesktopSettings(true);
      await writeDockIconVisibility(visible);
      setDockIconVisible(visible);
      notify.success(visible ? t("已显示 Dock 栏图标") : t("已隐藏 Dock 栏图标"));
    } catch (cause) {
      notify.error(errorText(cause));
    } finally {
      setLoadingDesktopSettings(false);
    }
  };

  const checkUpdate = async () => {
    try {
      const nextVersion = await updateStore.check();
      if (nextVersion) {
        notify.info(t("发现新版本 {version}", { version: nextVersion }));
      } else {
        notify.success(t("当前已是最新版本"));
      }
    } catch (cause) {
      notify.error(t("检查更新失败：{error}", { error: errorText(cause) }));
    }
  };

  const updateNow = async () => {
    try {
      await updateStore.install();
    } catch (cause) {
      notify.error(t("安装更新失败：{error}", { error: errorText(cause) }));
    }
  };

  return (
    <SectionCard
      icon={<AppWindow className="h-4 w-4" />}
      title={t("应用设置")}
    >
      <div className="divide-y divide-border-subtle">
        <div className="flex items-center justify-between gap-4 py-3 first:pt-0">
          <div className="min-w-0 space-y-0.5">
            <div className="text-[13px] font-medium text-primary">{t("开机启动")}</div>
            <p className="text-xs text-subtle leading-relaxed">
              {t("登录系统后自动启动应用。")}
            </p>
          </div>
          <Switch
            checked={autostart}
            disabled={!native || loadingAutostart}
            ariaLabel={t("开机启动")}
            onCheckedChange={(enabled) => void toggleAutostart(enabled)}
          />
        </div>

        {autostart && (
          <div className="flex items-center justify-between gap-4 py-3">
            <div className="min-w-0 space-y-0.5">
              <div className="text-[13px] font-medium text-primary">{t("静默启动")}</div>
              <p className="text-xs text-subtle leading-relaxed">
                {t("开机启动时不显示主窗口，仅保留系统托盘图标。")}
              </p>
            </div>
            <Switch
              checked={silentStart}
              disabled={!native || loadingDesktopSettings}
              ariaLabel={t("静默启动")}
              onCheckedChange={(enabled) => void toggleSilentStart(enabled)}
            />
          </div>
        )}

        {dockVisibilitySetting && (
          <div className="flex items-center justify-between gap-4 py-3">
            <div className="min-w-0 space-y-0.5">
              <div className="text-[13px] font-medium text-primary">
                {t("在 Dock 栏显示")}
              </div>
              <p className="text-xs text-subtle leading-relaxed">
                {t("关闭后隐藏 Dock 栏图标，仍可通过菜单栏图标打开应用。")}
              </p>
            </div>
            <Switch
              checked={dockIconVisible}
              disabled={loadingDesktopSettings}
              ariaLabel={t("在 Dock 栏显示")}
              onCheckedChange={(visible) => void toggleDockIcon(visible)}
            />
          </div>
        )}

        <div className="flex flex-wrap items-center justify-between gap-4 py-3 last:pb-0">
          <div className="min-w-0 space-y-0.5">
            <div className="flex items-center gap-2">
              <span className="text-[13px] font-medium text-primary">{t("软件更新")}</span>
              {availableVersion && (
                <Badge variant="accent" size="sm">
                  {availableVersion}
                </Badge>
              )}
            </div>
            <p className="text-xs text-subtle leading-relaxed">
              {availableVersion
                ? t("版本 {version} 可以安装", { version: availableVersion })
                : t("当前版本 {version}", { version })}
            </p>
          </div>
          {availableVersion ? (
            <Button
              size="sm"
              variant="primary"
              loading={installing}
              disabled={installing}
              onClick={() => void updateNow()}
            >
              {!installing && <Download className="h-3.5 w-3.5" />}
              <span>{installing ? t("安装中…") : t("下载并安装")}</span>
            </Button>
          ) : (
            <Button
              size="sm"
              variant="secondary"
              loading={checking}
              disabled={!native || checking}
              onClick={() => void checkUpdate()}
            >
              {!checking && <RefreshCw className="h-3.5 w-3.5" />}
              <span>{checking ? t("检查中…") : t("检查更新")}</span>
            </Button>
          )}
        </div>
      </div>
    </SectionCard>
  );
}
