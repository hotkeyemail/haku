"use client";

import * as React from "react";
import { Radio as RadioPrimitive } from "@base-ui/react/radio";
import { RadioGroup as RadioGroupPrimitive } from "@base-ui/react/radio-group";
import { cn } from "cn";

type SegmentedOption = { value: string; label: React.ReactNode; disabled?: boolean };

/**
 * Exactly one choice from a few, such as a time range: `[24h]  7d  30d`. The chosen option is
 * written in brackets and the others are muted; the brackets are always laid out, so nothing
 * moves when the choice changes. A radio group underneath: arrow keys move and choose. Needs an
 * `aria-label`.
 */
function SegmentedControl({
  options,
  className,
  ...props
}: Omit<RadioGroupPrimitive.Props, "children"> & { options: SegmentedOption[] }) {
  return (
    <RadioGroupPrimitive
      data-slot="segmented-control"
      defaultValue={props.value === undefined ? options[0]?.value : undefined}
      className={cn("inline-flex w-fit items-center gap-1 text-xs", className)}
      {...props}
    >
      {options.map((o) => (
        <RadioPrimitive.Root
          key={o.value}
          value={o.value}
          disabled={o.disabled}
          data-slot="segmented-control-item"
          className="group/segment inline-flex h-7 cursor-pointer items-center rounded-none px-0.5 text-xs whitespace-nowrap text-muted-foreground transition-colors outline-none select-none hover:text-foreground focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-offset-2 focus-visible:outline-ring disabled:cursor-not-allowed disabled:opacity-50 data-checked:cursor-default data-checked:text-foreground motion-reduce:transition-none"
        >
          <span
            aria-hidden
            className="text-transparent group-data-checked/segment:text-muted-foreground"
          >
            [
          </span>
          {o.label}
          <span
            aria-hidden
            className="text-transparent group-data-checked/segment:text-muted-foreground"
          >
            ]
          </span>
        </RadioPrimitive.Root>
      ))}
    </RadioGroupPrimitive>
  );
}

export { SegmentedControl, type SegmentedOption };
