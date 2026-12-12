import { useId, type ReactNode } from "react";
import {
  FloatingFocusManager,
  FloatingOverlay,
  FloatingPortal,
  useDismiss,
  useFloating,
  useInteractions,
  useRole,
} from "@floating-ui/react";
import { X } from "lucide-react";
import { cn } from "../../shared/lib/cn";
import { Button } from "./Button";
import { ClothSurface } from "./ClothSurface";

const modalSizes = {
  sm: "max-w-[420px]",
  md: "max-w-[540px]",
  lg: "max-w-[720px]",
  xl: "max-w-[880px]",
};

export interface ModalProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title: ReactNode;
  description?: ReactNode;
  size?: keyof typeof modalSizes;
  footer?: ReactNode;
  children: ReactNode;
  preventClose?: boolean;
  className?: string;
}

export function Modal({
  open,
  onOpenChange,
  title,
  description,
  size = "md",
  footer,
  children,
  preventClose = false,
  className,
}: ModalProps) {
  const titleId = useId();
  const descriptionId = useId();
  const { refs, context } = useFloating({ open, onOpenChange });
  const { getFloatingProps } = useInteractions([
    useRole(context),
    useDismiss(context, {
      enabled: !preventClose,
      outsidePress: (event) =>
        event.target instanceof HTMLElement && event.target.hasAttribute("data-modal-overlay"),
    }),
  ]);

  if (!open) return null;

  return (
    <FloatingPortal>
      <FloatingOverlay
        lockScroll
        data-modal-overlay=""
        className="z-[100] grid place-items-center bg-[var(--fabric-scrim)] backdrop-blur-[2px] animate-ui-fade"
      >
        <FloatingFocusManager context={context}>
          <ClothSurface
            ref={refs.setFloating}
            mode="pop"
            aria-modal="true"
            aria-labelledby={titleId}
            aria-describedby={descriptionId}
            className={cn("fui-dialog w-[calc(100vw-32px)] outline-none", modalSizes[size])}
            bodyClassName={cn("flex max-h-[86vh] flex-col text-primary", className)}
            innerClassName="flex min-h-0 flex-1 flex-col"
            {...getFloatingProps()}
          >
            <div className="flex items-start justify-between gap-4 border-b border-[var(--fabric-hairline)] px-5 py-4 shrink-0">
              <div className="min-w-0">
                <h2 id={titleId} className="dlg__title text-[15px] font-semibold leading-snug text-primary">
                  {title}
                </h2>
                {description ? (
                  <div id={descriptionId} className="dlg__desc mt-1 text-xs text-secondary leading-relaxed">
                    {description}
                  </div>
                ) : (
                  <div id={descriptionId} className="dlg__desc sr-only">
                    {typeof title === "string" ? title : t("对话框")}
                  </div>
                )}
              </div>
              <button
                type="button"
                onClick={() => onOpenChange(false)}
                disabled={preventClose}
                aria-label={t("关闭")}
                className="flex h-7 w-7 shrink-0 items-center justify-center rounded-[10px] text-subtle transition-colors hover:bg-[var(--fabric-raised)] hover:text-primary disabled:pointer-events-none disabled:opacity-40"
              >
                <X className="h-4 w-4" />
              </button>
            </div>
            <div className="flex-1 overflow-y-auto px-5 py-4">{children}</div>
            {footer && (
              <div className="dlg__actions mt-0 flex flex-wrap items-center justify-end gap-2 border-t border-[var(--fabric-hairline)] bg-[var(--fabric-surface)] px-5 py-3.5 shrink-0">
                {footer}
              </div>
            )}
          </ClothSurface>
        </FloatingFocusManager>
      </FloatingOverlay>
    </FloatingPortal>
  );
}

export interface ConfirmDialogProps {
  open: boolean;
  title: ReactNode;
  description?: ReactNode;
  children?: ReactNode;
  confirmLabel?: string;
  cancelLabel?: string;
  variant?: "primary" | "danger";
  size?: keyof typeof modalSizes;
  busy?: boolean;
  confirmDisabled?: boolean;
  onConfirm: () => void;
  onCancel: () => void;
}

export function ConfirmDialog({
  open,
  title,
  description,
  children,
  confirmLabel,
  cancelLabel,
  variant = "primary",
  size = "sm",
  busy = false,
  confirmDisabled = false,
  onConfirm,
  onCancel,
}: ConfirmDialogProps) {
  return (
    <Modal
      open={open}
      onOpenChange={(next) => {
        if (!next) onCancel();
      }}
      title={title}
      description={description}
      size={size}
      preventClose={busy}
      footer={
        <>
          <Button variant="ghost" size="sm" disabled={busy} onClick={onCancel}>
            {cancelLabel ?? t("取消")}
          </Button>
          <Button
            variant={variant}
            size="sm"
            loading={busy}
            disabled={confirmDisabled}
            onClick={onConfirm}
          >
            {confirmLabel ?? t("确认")}
          </Button>
        </>
      }
    >
      {children}
    </Modal>
  );
}
