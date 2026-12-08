import type { ComponentPropsWithoutRef } from "react";
import * as TabsPrimitive from "@radix-ui/react-tabs";
import { cn } from "../../shared/lib/cn";

export const Tabs = TabsPrimitive.Root;

export function TabsList({
  className,
  variant = "segmented",
  ...props
}: ComponentPropsWithoutRef<typeof TabsPrimitive.List> & {
  variant?: "segmented" | "underline";
}) {
  return (
    <TabsPrimitive.List
      className={cn(
        variant === "segmented"
          ? "inline-flex items-center gap-1 rounded-lg border border-border-default bg-muted p-1"
          : "flex items-center gap-1 border-b border-border-subtle",
        className,
      )}
      {...props}
    />
  );
}

export function TabsTrigger({
  className,
  variant = "segmented",
  ...props
}: ComponentPropsWithoutRef<typeof TabsPrimitive.Trigger> & {
  variant?: "segmented" | "underline";
}) {
  return (
    <TabsPrimitive.Trigger
      className={cn(
        "inline-flex items-center justify-center gap-1.5 whitespace-nowrap font-medium transition-all outline-none select-none disabled:pointer-events-none disabled:opacity-45",
        variant === "segmented"
          ? "rounded-md border border-transparent px-3 py-1.5 text-[13px] text-secondary hover:text-primary data-[state=active]:border-border-default data-[state=active]:bg-elevated data-[state=active]:text-primary data-[state=active]:shadow-[var(--shadow-sm)]"
          : "relative -mb-px border-b-2 border-transparent px-3.5 py-2.5 text-[13px] text-secondary hover:text-primary data-[state=active]:border-accent data-[state=active]:text-primary",
        className,
      )}
      {...props}
    />
  );
}

export function TabsContent({
  className,
  ...props
}: ComponentPropsWithoutRef<typeof TabsPrimitive.Content>) {
  return (
    <TabsPrimitive.Content
      className={cn("outline-none focus-visible:ring-0", className)}
      {...props}
    />
  );
}
