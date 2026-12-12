import { Toaster, toast } from "../fabricui/toast";

export const notify = {
  info: (message: string, duration = 4_000) => {
    toast.info(message, { duration });
  },
  success: (message: string, duration = 4_000) => {
    toast.success(message, { duration });
  },
  warning: (message: string, duration = 4_000) => {
    toast.warning(message, { duration });
  },
  error: (message: string, duration = 4_000) => {
    toast.error(message, { duration });
  },
};

export function AppToaster() {
  return <Toaster max={3} duration={4_000} />;
}
