import { cn } from "cn";

/**
 * A read-only list of steps. Each item has a status mark, + for done and - for to do, with no
 * brackets and no hover: it cannot be clicked. Use Checkbox for something the user can toggle.
 */
function Checklist({ className, ...props }: React.ComponentProps<"ul">) {
  return (
    <ul
      data-slot="checklist"
      className={cn("flex flex-col gap-2.5 text-sm", className)}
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
          "inline-block w-[1ch] text-center font-medium",
          done ? "text-success" : "text-muted-foreground",
        )}
      >
        {done ? "+" : "-"}
      </span>
      <span
        className={cn(
          "flex flex-1 items-center gap-3",
          done && "text-muted-foreground line-through",
        )}
      >
        {children}
      </span>
      <span className="sr-only">{done ? "done" : "to do"}</span>
    </li>
  );
}

export { Checklist, ChecklistItem };
