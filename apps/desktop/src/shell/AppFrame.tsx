import { Outlet } from "react-router-dom";
import { desktopPlatform } from "../shared/native/platform";
import { AppHeader } from "./AppHeader";

const currentPlatform = desktopPlatform();
document.documentElement.dataset.platform = currentPlatform;

export function AppFrame() {
  const platform = currentPlatform;
  const nativeDesktop = "__TAURI_INTERNALS__" in window;

  return (
    <div className="flex h-full w-full flex-col overflow-hidden bg-canvas text-primary">
      <AppHeader platform={platform} nativeDesktop={nativeDesktop} />
      <div className="flex min-h-0 flex-1 overflow-hidden">
        <Outlet />
      </div>
    </div>
  );
}
