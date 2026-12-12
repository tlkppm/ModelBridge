import type { ComponentProps, ReactNode } from "react";
import { cn } from "../../shared/lib/cn";
import { Popover, PopoverClose, PopoverContent, PopoverTrigger } from "./Popover";

export function DropdownMenu({ children }: { children: ReactNode }) {
  return (
    <Popover role="menu" align="end">
      {children}
    </Popover>
  );
}

export const DropdownMenuTrigger = PopoverTrigger;

export function DropdownMenuContent({ children }: { children: ReactNode }) {
  return (
    <PopoverContent portalClassName="fui-dropdown z-[160]" className="min-w-[168px] p-1.5">
      {children}
    </PopoverContent>
  );
}

export function DropdownMenuItem({
  className,
  danger,
  onSelect,
  ...props
}: Omit<ComponentProps<"button">, "onSelect"> & { danger?: boolean; onSelect: () => void }) {
  return (
    <PopoverClose
      role="menuitem"
      data-danger={danger || undefined}
      className={cn("dd__item w-full text-[13px] outline-none disabled:opacity-45", className)}
      onClick={onSelect}
      {...props}
    />
  );
}

export function DropdownMenuSeparator() {
  return <div role="separator" className="dd__sep" />;
}
