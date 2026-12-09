"use client";

import * as React from "react";
import { Radio as RadioPrimitive } from "@base-ui/react/radio";
import { RadioGroup as RadioGroupPrimitive } from "@base-ui/react/radio-group";
import { cn } from "cn";
import { textVariants } from "./text";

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
      className={cn(
        textVariants({ size: "xs" }),
        "inline-flex w-fit items-center gap-1",
        className,
      )}
      {...props}
    >
      {options.map((o) => (
        <RadioPrimitive.Root
          key={o.value}
          value={o.value}
          disabled={o.disabled}
          data-slot="segmented-control-item"
          className={cn(
            textVariants({ size: "xs", tone: "muted" }),
            "group/segment inline-flex h-7 cursor-pointer items-center px-0.5 whitespace-nowrap transition-colors outline-none select-none hover:fg-foreground focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-offset-2 focus-visible:outline-ring disabled:cursor-not-allowed disabled:opacity-50 data-checked:cursor-default data-checked:fg-foreground motion-reduce:transition-none",
          )}
        >
          <span
            aria-hidden
            className="opacity-0 group-data-checked/segment:fg-muted-foreground group-data-checked/segment:opacity-100"
          >
            [
          </span>
          {o.label}
          <span
            aria-hidden
            className="opacity-0 group-data-checked/segment:fg-muted-foreground group-data-checked/segment:opacity-100"
          >
            ]
          </span>
        </RadioPrimitive.Root>
      ))}
    </RadioGroupPrimitive>
  );
}

export { SegmentedControl, type SegmentedOption };
