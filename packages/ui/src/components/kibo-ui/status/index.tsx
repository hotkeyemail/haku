import type { ComponentProps, HTMLAttributes } from "react";
import { Badge } from "@haku/ui/components/badge";
import { cn } from "@haku/ui/lib/utils";

export type StatusProps = ComponentProps<typeof Badge> & {
  status: "online" | "offline" | "maintenance" | "degraded";
};

export const Status = ({ className, status, ...props }: StatusProps) => (
  <Badge
    className={cn(
      "inline-flex h-6 items-center gap-2 overflow-visible px-2.5",
      "group/status",
      status,
      className,
    )}
    variant="outline"
    {...props}
  />
);

export type StatusIndicatorProps = HTMLAttributes<HTMLSpanElement>;

export const StatusIndicator = ({ className, ...props }: StatusIndicatorProps) => (
  <span aria-hidden="true" className={cn("relative flex size-2", className)} {...props}>
    <span
      className={cn(
        "relative inline-flex size-2 status-glow",
        "group-[.online]/status:text-success group-[.offline]/status:text-destructive group-[.maintenance]/status:text-info group-[.degraded]/status:text-warning",
        "group-[.online]/status:bg-success",
        "group-[.offline]/status:bg-destructive",
        "group-[.maintenance]/status:bg-info",
        "group-[.degraded]/status:bg-warning",
      )}
    />
  </span>
);

export type StatusLabelProps = HTMLAttributes<HTMLSpanElement>;

export const StatusLabel = ({ className, children, ...props }: StatusLabelProps) => (
  <span className={cn("text-muted-foreground", className)} {...props}>
    {children ?? (
      <>
        <span className="hidden group-[.online]/status:block">Online</span>
        <span className="hidden group-[.offline]/status:block">Offline</span>
        <span className="hidden group-[.maintenance]/status:block">Maintenance</span>
        <span className="hidden group-[.degraded]/status:block">Degraded</span>
      </>
    )}
  </span>
);
