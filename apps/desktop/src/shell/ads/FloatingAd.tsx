import { useEffect, useRef } from "react";
import { createPortal } from "react-dom";
import { ExternalLink, X } from "lucide-react";
import { Button } from "../../components/ui";
import type { AdAction, AdSlot } from "./types";

type FloatingAdProps = {
  ad: AdSlot;
  trigger: HTMLButtonElement | null;
  onClose: () => void;
  onAction: (action: AdAction) => void;
};

export function FloatingAd({ ad, trigger, onClose, onAction }: FloatingAdProps) {
  const dialog = useRef<HTMLDivElement>(null);

  useEffect(() => {
    dialog.current?.focus();
    const handlePointerDown = (event: PointerEvent) => {
      const target = event.target as Node;
      if (!dialog.current?.contains(target) && !trigger?.contains(target)) onClose();
    };
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      onClose();
      trigger?.focus();
    };
    document.addEventListener("pointerdown", handlePointerDown);
    document.addEventListener("keydown", handleKeyDown);
    return () => {
      document.removeEventListener("pointerdown", handlePointerDown);
      document.removeEventListener("keydown", handleKeyDown);
    };
  }, [onClose, trigger]);

  return createPortal(
    <div
      id="menu-ad-dialog"
      ref={dialog}
      role="dialog"
      aria-modal="false"
      aria-label={ad.content.title}
      tabIndex={-1}
      className="fixed bottom-4 left-4 z-[200] flex max-h-[min(420px,calc(100vh-32px))] w-80 flex-col overflow-hidden rounded-2xl border border-border-default bg-elevated text-primary shadow-[var(--shadow-lg)] outline-none animate-ui-popover"
    >
      <div className="relative h-28 shrink-0 overflow-hidden bg-muted">
        <img src={ad.content.imageUrl} alt="" className="h-full w-full object-cover" />
        <span className="absolute left-2.5 top-2.5 rounded-md bg-black/60 px-2 py-0.5 text-[10px] font-medium text-white backdrop-blur-sm">
          {t("推广")}
        </span>
        <button
          type="button"
          aria-label={t("关闭广告")}
          onClick={() => {
            onClose();
            trigger?.focus();
          }}
          className="absolute right-2.5 top-2.5 flex h-6 w-6 items-center justify-center rounded-full bg-black/55 text-white backdrop-blur-sm transition-colors hover:bg-black/75"
        >
          <X className="h-3.5 w-3.5" />
        </button>
      </div>
      <div className="flex flex-1 flex-col gap-3 overflow-y-auto p-4">
        <div>
          <h2 className="text-sm font-semibold text-primary">{ad.content.title}</h2>
          <p className="mt-1 text-xs leading-relaxed text-secondary">{ad.content.description}</p>
        </div>
        {ad.content.details.map((detail, index) => (
          <div
            key={`detail-${index}-${detail.label}`}
            className="rounded-lg border border-border-subtle bg-surface px-3 py-2"
          >
            <h3 className="text-[11px] font-medium text-subtle">{detail.label}</h3>
            <p className="mt-0.5 text-xs text-primary">{detail.value}</p>
          </div>
        ))}
      </div>
      <div className="border-t border-border-subtle bg-surface/60 p-3">
        <Button
          variant="primary"
          size="sm"
          className="w-full"
          onClick={() => {
            onClose();
            onAction(ad.content.button.action);
          }}
        >
          <span>{ad.content.button.label}</span>
          <ExternalLink className="h-3.5 w-3.5" />
        </Button>
      </div>
    </div>,
    document.body,
  );
}
