import { textVariants } from "@haku/ui/components/text";
import { cn } from "cn";

/**
 * A read-only list of steps. Each item has a status mark, + for done and - for to do, with no
 * brackets and no hover: it cannot be clicked. Use Checkbox for something the user can toggle.
 */
function Checklist({ className, ...props }: React.ComponentProps<"ul">) {
  return (
    <ul
      data-slot="checklist"
      className={cn(textVariants({ size: "sm" }), "flex flex-col gap-3", className)}
      {...props}
    />
  );
}

function ChecklistItem({
  done = false,
  className,
  children,
  ...props
}: React.ComponentProps<"li"> & { done?: boolean }) {
  return (
    <li
      data-slot="checklist-item"
      data-done={done || undefined}
      className={cn("flex items-center gap-3", className)}
      {...props}
    >
      <span
        aria-hidden
        className={cn(
          "inline-block w-ch text-center font-medium",
          done ? textVariants({ tone: "success" }) : textVariants({ tone: "muted" }),
        )}
      >
        {done ? "+" : "-"}
      </span>
      <span
        className={cn(
          "flex flex-1 items-center gap-3",
          done && cn(textVariants({ tone: "muted" }), "line-through"),
        )}
      >
        {children}
      </span>
      <span className="sr-only">{done ? "done" : "to do"}</span>
    </li>
  );
}

export { Checklist, ChecklistItem };
