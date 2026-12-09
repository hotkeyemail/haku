import { textVariants } from "@haku/ui/components/text";
import { createContext, use } from "react";
import type { ComponentProps, HTMLAttributes } from "react";
import { Badge } from "@haku/ui/components/badge";
import { cn } from "@haku/ui/lib/utils";

type StatusValue = "online" | "offline" | "maintenance" | "degraded";

const StatusContext = createContext<StatusValue>("online");

const indicatorClass: Record<StatusValue, string> = {
  online: cn(textVariants({ tone: "success" }), "bg-success"),
  offline: cn(textVariants({ tone: "destructive" }), "bg-destructive"),
  maintenance: cn(textVariants({ tone: "info" }), "bg-info"),
  degraded: cn(textVariants({ tone: "warning" }), "bg-warning"),
};

const statusText: Record<StatusValue, string> = {
  online: "Online",
  offline: "Offline",
  maintenance: "Maintenance",
  degraded: "Degraded",
};

export type StatusProps = ComponentProps<typeof Badge> & {
  status: StatusValue;
};

export const Status = ({ className, status, ...props }: StatusProps) => (
  <StatusContext value={status}>
    <Badge
      className={cn("inline-flex items-center gap-2 overflow-visible", status, className)}
      variant="outline"
      {...props}
    />
  </StatusContext>
);

export type StatusIndicatorProps = HTMLAttributes<HTMLSpanElement>;

export const StatusIndicator = ({ className, ...props }: StatusIndicatorProps) => {
  const status = use(StatusContext);
  return (
    <span aria-hidden="true" className={cn("relative flex size-2", className)} {...props}>
      <span className={cn("relative inline-flex size-2 status-glow", indicatorClass[status])} />
    </span>
  );
};

export type StatusLabelProps = HTMLAttributes<HTMLSpanElement>;

export const StatusLabel = ({ className, children, ...props }: StatusLabelProps) => {
  const status = use(StatusContext);
  return (
    <span className={cn(textVariants({ tone: "muted" }), className)} {...props}>
      {children ?? statusText[status]}
    </span>
  );
};
