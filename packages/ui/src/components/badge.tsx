import { textVariants } from "@haku/ui/components/text";
import { mergeProps } from "@base-ui/react/merge-props";
import { useRender } from "@base-ui/react/use-render";
import { cva, type VariantProps } from "class-variance-authority";
import { cn } from "cn";

const badgeVariants = cva(
  [
    textVariants({ size: "xs" }),
    "group/badge inline-flex h-6 w-fit shrink-0 items-center justify-center gap-1.5 overflow-hidden border border-transparent px-3 font-medium whitespace-nowrap transition-all focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-offset-2 focus-visible:outline-ring has-data-[icon=inline-end]:pr-2 has-data-[icon=inline-start]:pl-2 aria-invalid:border-destructive [&>svg]:pointer-events-none [&>svg]:size-3!",
  ],
  {
    variants: {
      variant: {
        default: cn(textVariants({ tone: "inverse" }), "bg-primary [a]:hover:bg-primary/80"),
        secondary: cn(
          textVariants({ tone: "foreground" }),
          "bg-secondary [a]:hover:bg-secondary/80",
        ),
        destructive: cn(
          textVariants({ tone: "destructive" }),
          "bg-destructive/10 dark:bg-destructive/20 [a]:hover:bg-destructive/20",
        ),
        outline: cn(
          textVariants({ tone: "foreground" }),
          "border-border [a]:hover:bg-muted [a]:hover:fg-muted-foreground",
        ),
        ghost: "hover:bg-muted hover:fg-muted-foreground dark:hover:bg-muted/50",
        link: cn(textVariants({ tone: "foreground" }), "underline-offset-4 hover:underline"),
      },
    },
    defaultVariants: {
      variant: "default",
    },
  },
);

function Badge({
  className,
  variant = "default",
  render,
  ...props
}: useRender.ComponentProps<"span"> & VariantProps<typeof badgeVariants>) {
  return useRender({
    defaultTagName: "span",
    props: mergeProps<"span">(
      {
        className: cn(badgeVariants({ variant }), className),
      },
      props,
    ),
    render,
    state: {
      slot: "badge",
      variant,
    },
  });
}

export { Badge, badgeVariants };
