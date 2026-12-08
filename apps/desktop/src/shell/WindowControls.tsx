import { getCurrentWindow } from "@tauri-apps/api/window";
import { useEffect, useState } from "react";
import { Copy, Minus, Square, X } from "lucide-react";

export function WindowControls() {
  const [maximized, setMaximized] = useState(false);

  useEffect(() => {
    const appWindow = getCurrentWindow();
    let disposed = false;
    let unlisten: (() => void) | undefined;

    const updateMaximized = async () => {
      const next = await appWindow.isMaximized();
      if (!disposed) setMaximized(next);
    };

    void updateMaximized();
    void appWindow
      .onResized(() => void updateMaximized())
      .then((stop) => {
        if (disposed) stop();
        else unlisten = stop;
      });

    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  const appWindow = getCurrentWindow();
  const maximizeLabel = maximized ? t("还原窗口") : t("最大化窗口");

  return (
    <div className="flex h-full items-stretch">
      <button
        type="button"
        aria-label={t("最小化窗口")}
        title={t("最小化窗口")}
        onClick={() => void appWindow.minimize()}
        className="flex w-11 items-center justify-center text-secondary transition-colors hover:bg-hover hover:text-primary"
      >
        <Minus className="h-3.5 w-3.5" />
      </button>
      <button
        type="button"
        aria-label={maximizeLabel}
        title={maximizeLabel}
        onClick={() => void appWindow.toggleMaximize()}
        className="flex w-11 items-center justify-center text-secondary transition-colors hover:bg-hover hover:text-primary"
      >
        {maximized ? <Copy className="h-3 w-3" /> : <Square className="h-3 w-3" />}
      </button>
      <button
        type="button"
        aria-label={t("关闭窗口")}
        title={t("关闭窗口")}
        onClick={() => void appWindow.close()}
        className="flex w-11 items-center justify-center text-secondary transition-colors hover:bg-danger hover:text-white"
      >
        <X className="h-3.5 w-3.5" />
      </button>
    </div>
  );
}
