import { cn } from "cn";
import { PAGE_MAX_W } from "@/lib/layout";
import type { ReactNode } from "react";

export function PageHeader({
  title,
  subtitle,
  actions,
}: {
  title: ReactNode;
  subtitle?: ReactNode;
  actions?: ReactNode;
}) {
  return (
    <header className="shrink-0 border-b border-border bg-background px-5 py-3">
      <div className={cn("mx-auto flex w-full flex-wrap items-center gap-3", PAGE_MAX_W)}>
        <div className="flex min-w-0 flex-1 flex-wrap items-baseline gap-x-2 gap-y-0.5">
          <h1 className="min-w-0 break-words text-base font-semibold tracking-tight">{title}</h1>
          {subtitle && <span className="min-w-0 break-words text-xs text-muted-foreground">{subtitle}</span>}
        </div>
        {actions && <div className="flex shrink-0 flex-wrap items-center gap-2">{actions}</div>}
      </div>
    </header>
  );
}
