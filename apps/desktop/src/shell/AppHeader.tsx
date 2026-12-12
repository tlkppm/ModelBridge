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
    <header className="relative flex h-10 shrink-0 select-none items-center justify-between border-b border-[var(--fabric-hairline)] bg-[var(--fabric-surface)] px-3.5">
      <div className="absolute inset-0" data-tauri-drag-region aria-hidden="true" />
      <div className="relative z-10 flex items-center gap-2.5 pointer-events-none">
        {showMacTrafficLights && (
          <div className="pointer-events-auto mr-1">
            <MacTrafficLights />
          </div>
        )}
        {isNativeMac && <div className="w-[68px] shrink-0" aria-hidden="true" />}
        <div className="flex items-center gap-2" aria-label="ModelBridge">
          <img src={appIcon} alt="" className="h-[18px] w-[18px] rounded-[5px]" />
          <span className="text-[13px] font-semibold tracking-tight text-primary">ModelBridge</span>
          <span className="rounded-full bg-[var(--fabric-raised)] px-2 py-0.5 font-mono text-[11px] font-medium leading-none text-secondary shadow-[var(--fabric-edge)] tabular-nums">
            v{version}
          </span>
        </div>
      </div>
      {showNativeControls && (
        <div className="relative z-10 -mr-3.5 flex h-full items-stretch">
          <WindowControls />
        </div>
      )}
    </header>
  );
}
