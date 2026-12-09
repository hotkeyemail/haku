import * as React from "react";
import { cn } from "cn";
import { textVariants } from "./text";

function Textarea({ className, ...props }: React.ComponentProps<"textarea">) {
  return (
    <textarea
      data-slot="textarea"
      className={cn(
        textVariants({ size: "xs" }),
        "flex field-sizing-content min-h-16 w-full border border-input bg-transparent px-3 py-2 transition-colors outline-none placeholder:fg-muted-foreground focus-visible:border-foreground disabled:cursor-not-allowed disabled:bg-input/50 disabled:opacity-50 aria-invalid:border-destructive dark:disabled:bg-input/80",
        className,
      )}
      {...props}
    />
  );
}

export { Textarea };
