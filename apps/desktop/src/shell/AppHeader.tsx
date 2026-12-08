import { useEffect, useState } from "react";
import appIcon from "../../src-tauri/icons/32x32.png";
import { currentAppVersion } from "../shared/native/appLifecycle";
import type { DesktopPlatform } from "../shared/native/platform";
import { MacTrafficLights } from "./MacTrafficLights";
import { WindowControls } from "./WindowControls";

type AppHeaderProps = {
  platform: DesktopPlatform;
  nativeDesktop: boolean;
};

export function AppHeader({ platform, nativeDesktop }: AppHeaderProps) {
  const showMacTrafficLights = !nativeDesktop && platform === "macos";
  const showNativeControls = nativeDesktop && platform !== "macos";
  const isNativeMac = nativeDesktop && platform === "macos";
  const [version, setVersion] = useState("…");

  useEffect(() => {
    let disposed = false;
    void currentAppVersion()
      .then((next) => {
        if (!disposed) setVersion(next);
      })
      .catch(() => {
        if (!disposed) setVersion("—");
      });
    return () => {
      disposed = true;
    };
  }, []);

  return (
    <header className="relative flex h-9 shrink-0 select-none items-center justify-between border-b border-border-subtle bg-sidebar px-3">
      <div className="absolute inset-0" data-tauri-drag-region aria-hidden="true" />
      <div className="relative z-10 flex items-center gap-2.5 pointer-events-none">
        {showMacTrafficLights && (
          <div className="pointer-events-auto mr-1">
            <MacTrafficLights />
          </div>
        )}
        {isNativeMac && <div className="w-[68px] shrink-0" aria-hidden="true" />}
        <div className="flex items-center gap-2" aria-label="ModelBridge">
          <img src={appIcon} alt="" className="h-4 w-4 rounded-[4px]" />
          <span className="text-xs font-semibold tracking-tight text-primary">ModelBridge</span>
          <span className="rounded-md border border-border-subtle bg-muted px-1.5 py-0.5 font-mono text-[10px] font-medium leading-none text-secondary tabular-nums">
            v{version}
          </span>
        </div>
      </div>
      {showNativeControls && (
        <div className="relative z-10 -mr-3 flex h-full items-stretch">
          <WindowControls />
        </div>
      )}
    </header>
  );
}
