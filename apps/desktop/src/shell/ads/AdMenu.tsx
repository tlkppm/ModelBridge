import { useLayoutEffect, useRef, useState, type RefObject } from "react";
import { Marquee } from "react-css-marquee";
import { X } from "lucide-react";
import type { AdSlot } from "./types";

type AdMenuProps = {
  ads: AdSlot[];
  activeAdId?: string;
  dismissingAdId?: string;
  readAdIds: ReadonlySet<string>;
  triggerRefs: RefObject<Map<string, HTMLButtonElement>>;
  onOpen: (ad: AdSlot) => void;
  onDismiss: (ad: AdSlot) => void;
};

function OverflowText({ children, className }: { children: string; className: string }) {
  const container = useRef<HTMLDivElement>(null);
  const text = useRef<HTMLSpanElement>(null);
  const [overflowing, setOverflowing] = useState(false);

  useLayoutEffect(() => {
    const viewport = container.current;
    if (!viewport) return;

    const update = () => {
      const element = text.current;
      if (!element) return;
      setOverflowing(element.scrollWidth > viewport.clientWidth + 1);
    };

    update();
    const observer = new ResizeObserver(update);
    observer.observe(viewport);
    if (text.current) observer.observe(text.current);
    let disposed = false;
    void document.fonts?.ready.then(() => {
      if (!disposed) update();
    });
    return () => {
      disposed = true;
      observer.disconnect();
    };
  }, [children, overflowing]);

  return (
    <div ref={container} className="w-full overflow-hidden whitespace-nowrap">
      {overflowing ? (
        <Marquee className="w-full" repeat loop={0} speed={12} gap={24}>
          <span ref={text} className={className}>
            {children}
          </span>
        </Marquee>
      ) : (
        <span ref={text} className={className}>
          {children}
        </span>
      )}
    </div>
  );
}

export function AdMenu({
  ads,
  activeAdId,
  dismissingAdId,
  readAdIds,
  triggerRefs,
  onOpen,
  onDismiss,
}: AdMenuProps) {
  if (ads.length === 0) return null;

  return (
    <div className="flex flex-col gap-1.5 px-2.5 pb-2" aria-label={t("推荐内容")}>
      {ads.map((ad) => (
        <div key={ad.id} className="group relative">
          <button
            ref={(node) => {
              if (node) triggerRefs.current.set(ad.id, node);
              else triggerRefs.current.delete(ad.id);
            }}
            type="button"
            title={`${ad.target.title}\n${ad.target.description}`}
            aria-label={`${ad.target.title}，${ad.target.description}${readAdIds.has(ad.id) ? "" : `，${t("未读")}`}`}
            aria-haspopup="dialog"
            aria-expanded={activeAdId === ad.id}
            aria-controls={activeAdId === ad.id ? "menu-ad-dialog" : undefined}
            onClick={() => onOpen(ad)}
            className="relative flex w-full items-center gap-2.5 rounded-lg border border-border-subtle bg-surface/80 p-2 text-left transition-colors hover:border-border-default hover:bg-hover"
          >
            {!readAdIds.has(ad.id) && (
              <span
                className="absolute right-1.5 top-1.5 h-2 w-2 rounded-full bg-danger"
                aria-hidden="true"
              />
            )}
            <img
              src={ad.target.imageUrl}
              alt=""
              className="h-7 w-7 shrink-0 rounded-md object-cover"
            />
            <div className="flex min-w-0 flex-1 flex-col gap-0.5">
              <OverflowText className="text-xs font-medium text-primary">
                {ad.target.title}
              </OverflowText>
              <OverflowText className="text-[11px] text-subtle">
                {ad.target.description}
              </OverflowText>
            </div>
          </button>
          <button
            type="button"
            aria-label={`${t("不再显示广告")}：${ad.target.title}`}
            aria-haspopup="dialog"
            aria-expanded={dismissingAdId === ad.id}
            aria-controls={dismissingAdId === ad.id ? "dismiss-ad-dialog" : undefined}
            onClick={() => onDismiss(ad)}
            className="absolute -right-1 -top-1 flex h-4 w-4 items-center justify-center rounded-full border border-border-default bg-elevated text-subtle opacity-0 shadow-sm transition-opacity hover:text-primary group-hover:opacity-100 focus:opacity-100"
          >
            <X className="h-2.5 w-2.5" />
          </button>
        </div>
      ))}
    </div>
  );
}
