import * as React from "react";
import { cva } from "class-variance-authority";
import { cn } from "cn";

import { StatusGlyph } from "@haku/ui/components/status-glyph";
import { textVariants } from "@haku/ui/components/text";

type StepState = "done" | "current" | "upcoming";
type Orientation = "horizontal" | "vertical";

const StepsContext = React.createContext<{ orientation: Orientation }>({
  orientation: "horizontal",
});
const StepContext = React.createContext<{ index: number; state: StepState }>({
  index: 0,
  state: "upcoming",
});

const stepsVariants = cva("flex", {
  variants: {
    orientation: {
      horizontal: "flex-row flex-wrap items-center gap-x-3 gap-y-2",
      vertical: "flex-col",
    },
  },
});

/**
 * A numbered progression, 01 › 02 › 03, for a flow with a fixed order such as setting up a
 * domain. `current` is the 0-based index of the step the user is on: earlier steps are done,
 * later ones upcoming. It shows progress and is not an input; the page owns the navigation.
 */
function Steps({
  current,
  orientation = "horizontal",
  className,
  children,
  ...props
}: Omit<React.ComponentProps<"ol">, "children"> & {
  current: number;
  orientation?: Orientation;
  children: React.ReactNode;
}) {
  const items = React.Children.toArray(children);
  return (
    <StepsContext.Provider value={{ orientation }}>
      <ol
        data-slot="steps"
        data-orientation={orientation}
        className={cn(stepsVariants({ orientation }), textVariants({ size: "xs" }), className)}
        {...props}
      >
        {items.map((child, index) => (
          <StepContext.Provider
            key={React.isValidElement(child) && child.key !== null ? child.key : index}
            value={{
              index,
              state: index < current ? "done" : index === current ? "current" : "upcoming",
            }}
          >
            {child}
            {orientation === "horizontal" && index < items.length - 1 && (
              <li aria-hidden role="presentation" className={textVariants({ tone: "muted" })}>
                ›
              </li>
            )}
          </StepContext.Provider>
        ))}
      </ol>
    </StepsContext.Provider>
  );
}

const stateText: Record<StepState, string> = {
  done: "completed",
  current: "current step",
  upcoming: "upcoming",
};

/** One step: its number, or `[✓]` once done, then a label and an optional description. */
function Step({
  label,
  description,
  className,
  ...props
}: Omit<React.ComponentProps<"li">, "children"> & {
  label: React.ReactNode;
  /** A line under the label. Shown in the vertical layout only. */
  description?: React.ReactNode;
}) {
  const { orientation } = React.useContext(StepsContext);
  const { index, state } = React.useContext(StepContext);
  const vertical = orientation === "vertical";

  return (
    <li
      data-slot="step"
      data-state={state}
      aria-current={state === "current" ? "step" : undefined}
      className={cn(
        "group/step relative flex gap-3",
        vertical ? "items-start pb-6 last:pb-0" : "items-center",
        state === "upcoming"
          ? textVariants({ tone: "muted" })
          : textVariants({ tone: "foreground" }),
        className,
      )}
      {...props}
    >
      {vertical && (
        <span
          aria-hidden
          data-state={state}
          className="absolute top-6 bottom-1 left-ch-rail w-px bg-border group-last/step:hidden data-[state=done]:bg-success/60"
        />
      )}
      <span
        aria-hidden
        className="inline-flex h-5 w-ch-3 shrink-0 items-center justify-center tabular-nums"
      >
        {state === "done" ? (
          <StatusGlyph kind="success" />
        ) : (
          <span
            className={cn(
              "px-ch-half",
              state === "current" &&
                cn(textVariants({ tone: "inverse" }), "bg-primary font-medium"),
            )}
          >
            {String(index + 1).padStart(2, "0")}
          </span>
        )}
      </span>
      <span className="flex min-w-0 flex-col gap-0.5">
        <span className={cn("leading-5", state === "current" && "font-medium")}>
          {label}
          <span className="sr-only"> ({stateText[state]})</span>
        </span>
        {vertical && description && (
          <span className={cn(textVariants({ size: "xs", tone: "muted" }), "leading-snug")}>
            {description}
          </span>
        )}
      </span>
    </li>
  );
}

export { Step, Steps };
