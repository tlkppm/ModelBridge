import { Toaster as SonnerToaster, toast } from "sonner";
import { useAppStore } from "../../shared/store/appStore";

export const notify = {
  info: (message: string, duration?: number) => toast(message, { duration }),
  success: (message: string, duration?: number) => toast.success(message, { duration }),
  warning: (message: string, duration?: number) => toast.warning(message, { duration }),
  error: (message: string, duration?: number) => toast.error(message, { duration }),
};

export function AppToaster() {
  const { theme } = useAppStore();
  return (
    <SonnerToaster
      position="bottom-right"
      theme={theme === "default-light" ? "light" : "dark"}
      richColors
      closeButton
      toastOptions={{
        classNames: {
          toast:
            "!rounded-xl !border !border-border-default !bg-elevated !text-primary !shadow-[var(--shadow-md)] !text-xs",
          title: "!text-xs !font-medium",
          description: "!text-xs !text-secondary",
        },
      }}
    />
  );
}
