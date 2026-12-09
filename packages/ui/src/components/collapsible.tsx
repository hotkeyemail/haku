"use client";

import { Collapsible as CollapsiblePrimitive } from "@base-ui/react/collapsible";
import { cn } from "cn";
import { textVariants } from "@haku/ui/components/text";

function Collapsible({ ...props }: CollapsiblePrimitive.Root.Props) {
  return <CollapsiblePrimitive.Root data-slot="collapsible" {...props} />;
}

/**
 * The button that opens and closes the panel. A `›` caret leads the label and turns to point down
 * while the panel is open, the same caret the sidebar and ledger use. There is no hover effect.
 */
function CollapsibleTrigger({ className, children, ...props }: CollapsiblePrimitive.Trigger.Props) {
  return (
    <CollapsiblePrimitive.Trigger
      data-slot="collapsible-trigger"
      className={cn(
        textVariants({ size: "xs", tone: "foreground" }),
        "group/collapsible-trigger inline-flex w-fit cursor-pointer items-center gap-2 outline-none select-none focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-offset-2 focus-visible:outline-ring disabled:cursor-not-allowed disabled:opacity-50",
        className,
      )}
      {...props}
    >
      <span
        aria-hidden
        className={cn(
          textVariants({ tone: "muted" }),
          "inline-block w-ch text-center group-data-panel-open/collapsible-trigger:rotate-90",
        )}
      >
        ›
      </span>
      {children}
    </CollapsiblePrimitive.Trigger>
  );
}

/** The collapsing content. Its height eases open and shut; under reduced motion it just appears. */
function CollapsibleContent({ className, ...props }: CollapsiblePrimitive.Panel.Props) {
  return (
    <CollapsiblePrimitive.Panel
      data-slot="collapsible-content"
      className={cn(
        "h-collapsible-panel overflow-hidden transition duration-150 ease-out data-ending-style:h-0 data-starting-style:h-0 motion-reduce:transition-none",
        className,
      )}
      {...props}
    />
  );
}

export { Collapsible, CollapsibleContent, CollapsibleTrigger };
