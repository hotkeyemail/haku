"use client";

import { ScrollArea as ScrollAreaPrimitive } from "@base-ui/react/scroll-area";
import { cn } from "cn";

type ScrollAreaProps = ScrollAreaPrimitive.Root.Props & {
  /** Which scrollbars to offer. Default `vertical`. */
  orientation?: "vertical" | "horizontal" | "both";
  /** Accessible name for the scrollable region. Give one: the region is a tab stop. */
  "aria-label"?: string;
};

function Bar({ orientation }: { orientation: "vertical" | "horizontal" }) {
  return (
    <ScrollAreaPrimitive.Scrollbar
      orientation={orientation}
      data-slot="scroll-area-scrollbar"
      className="flex touch-none rounded-none border-border bg-transparent p-px select-none data-[orientation=horizontal]:h-2.5 data-[orientation=horizontal]:flex-col data-[orientation=horizontal]:border-t data-[orientation=vertical]:w-2.5 data-[orientation=vertical]:border-l"
    >
      <ScrollAreaPrimitive.Thumb
        data-slot="scroll-area-thumb"
        className="relative flex-1 rounded-none bg-border hover:bg-muted-foreground/60 active:bg-muted-foreground"
      />
    </ScrollAreaPrimitive.Scrollbar>
  );
}

/**
 * Scrolling content in a box with a thin square scrollbar drawn in theme tokens. Size it with
 * `className` (a `max-h-*` or `h-*`). The viewport reserves a gutter the width of the scrollbar on an
 * axis that overflows, so content never sits under it. The viewport is keyboard focusable, so arrow keys scroll it.
 */
function ScrollArea({
  className,
  children,
  orientation = "vertical",
  "aria-label": ariaLabel,
  ...props
}: ScrollAreaProps) {
  return (
    <ScrollAreaPrimitive.Root
      data-slot="scroll-area"
      className={cn("relative flex min-h-0 w-full flex-col overflow-hidden", className)}
      {...props}
    >
      <ScrollAreaPrimitive.Viewport
        data-slot="scroll-area-viewport"
        aria-label={ariaLabel}
        className="size-full min-h-0 flex-1 rounded-none outline-none data-has-overflow-x:pb-2.5 data-has-overflow-y:pr-2.5 focus-visible:outline-2 focus-visible:outline-solid focus-visible:-outline-offset-2 focus-visible:outline-ring"
      >
        {children}
      </ScrollAreaPrimitive.Viewport>
      {orientation === "horizontal" ? null : <Bar orientation="vertical" />}
      {orientation === "vertical" ? null : <Bar orientation="horizontal" />}
      <ScrollAreaPrimitive.Corner className="bg-transparent" />
    </ScrollAreaPrimitive.Root>
  );
}

export { ScrollArea, type ScrollAreaProps };
