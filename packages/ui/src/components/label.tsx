import * as React from "react";
import { cn } from "cn";
import { textVariants } from "./text";

function Label({ className, ...props }: React.ComponentProps<"label">) {
  return (
    // oxlint-disable-next-line jsx-a11y/label-has-associated-control -- generic wrapper: the caller supplies htmlFor or nests the control
    <label
      data-slot="label"
      className={cn(
        textVariants({ size: "xs" }),
        "flex items-center gap-2 leading-none select-none group-data-[disabled=true]:pointer-events-none group-data-[disabled=true]:opacity-50 peer-disabled:cursor-not-allowed peer-disabled:opacity-50",
        className,
      )}
      {...props}
    />
  );
}

export { Label };
