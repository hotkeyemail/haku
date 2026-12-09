import { cn } from "cn";
import { textVariants } from "@haku/ui/components/text";

/** Top of a console page: breadcrumb slot, title, one-line description, actions on the right. */
function PageHeader({ className, ...props }: React.ComponentProps<"header">) {
  return (
    <header
      data-slot="page-header"
      className={cn("flex flex-col gap-4 border-b border-border pb-6", className)}
      {...props}
    />
  );
}

function PageHeaderRow({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="page-header-row"
      className={cn("flex flex-wrap items-end gap-x-6 gap-y-4", className)}
      {...props}
    />
  );
}

function PageHeaderTitle({ className, children, ...props }: React.ComponentProps<"h1">) {
  return (
    <h1
      data-slot="page-header-title"
      className={cn(
        textVariants({ variant: "heading", size: "lg" }),
        "flex items-center gap-4",
        className,
      )}
      {...props}
    >
      {children}
    </h1>
  );
}

function PageHeaderDescription({ className, ...props }: React.ComponentProps<"p">) {
  return (
    <p
      data-slot="page-header-description"
      className={cn(textVariants({ variant: "muted", size: "sm" }), "mt-2 max-w-xl", className)}
      {...props}
    />
  );
}

function PageHeaderActions({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="page-header-actions"
      className={cn("ml-auto flex items-center gap-3", className)}
      {...props}
    />
  );
}

export { PageHeader, PageHeaderRow, PageHeaderTitle, PageHeaderDescription, PageHeaderActions };
