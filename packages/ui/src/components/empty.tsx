import { cva, type VariantProps } from "class-variance-authority";
import { cn } from "cn";
import { textVariants } from "@haku/ui/components/text";

function Empty({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="empty"
      className={cn(
        "flex w-full min-w-0 flex-1 flex-col items-center justify-center gap-4 border-dashed p-6 text-center text-balance",
        className,
      )}
      {...props}
    />
  );
}

/** ASCII art for the common empty states. Pass `children` to draw your own. */
const emptyArt = {
  /** No mail yet: an open mailbox. */
  mail: String.raw`
   ____________
  /           /|
 /  @  ----  / |
/___________/  |
|  _______  |  /
| |_______| | /
|___________|/`,
  /** A search with no results: a magnifier over nothing. */
  search: String.raw`
     _____
   /       \
  |  . . .  |
  |  . . .  |
   \_______/
          \
           \
            \_`,
  /** Something went wrong: a face in a frame. */
  error: String.raw`
 .-------------.
 |  x       x  |
 |             |
 |    _____    |
 |   /     \   |
 '-------------'
      ! !`,
  /** No domains, or setup not started: an empty browser window. */
  domains: String.raw`
 +--------------------+
 | o o o              |
 +--------------------+
 |  https://          |
 |     . . .          |
 |  [ + add domain ]  |
 +--------------------+`,
} as const;

type EmptyArtVariant = keyof typeof emptyArt;

/** ASCII art for an empty state; hidden from screen readers. */
function EmptyArt({
  className,
  variant,
  children,
  ...props
}: React.ComponentProps<"pre"> & { variant?: EmptyArtVariant }) {
  return (
    <pre
      data-slot="empty-art"
      aria-hidden
      className={cn(
        textVariants({ variant: "muted", size: "xs" }),
        "text-left leading-tight select-none",
        className,
      )}
      {...props}
    >
      {children ?? (variant ? emptyArt[variant] : null)}
    </pre>
  );
}

function EmptyHeader({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="empty-header"
      className={cn("flex max-w-sm flex-col items-center gap-2", className)}
      {...props}
    />
  );
}

const emptyMediaVariants = cva(
  "mb-2 flex shrink-0 items-center justify-center [&_svg]:pointer-events-none [&_svg]:shrink-0",
  {
    variants: {
      variant: {
        default: "bg-transparent",
        icon: cn(
          textVariants({ tone: "foreground" }),
          "flex size-8 shrink-0 items-center justify-center border border-input svg-4",
        ),
      },
    },
    defaultVariants: {
      variant: "default",
    },
  },
);

function EmptyMedia({
  className,
  variant = "default",
  ...props
}: React.ComponentProps<"div"> & VariantProps<typeof emptyMediaVariants>) {
  return (
    <div
      data-slot="empty-icon"
      data-variant={variant}
      className={cn(emptyMediaVariants({ variant, className }))}
      {...props}
    />
  );
}

function EmptyTitle({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="empty-title"
      className={cn(textVariants({ variant: "heading" }), className)}
      {...props}
    />
  );
}

function EmptyDescription({ className, ...props }: React.ComponentProps<"p">) {
  return (
    <div
      data-slot="empty-description"
      className={cn(
        textVariants({ variant: "muted", size: "xs" }),
        "leading-relaxed [&>a]:underline [&>a]:underline-offset-4 [&>a:hover]:fg-primary",
        className,
      )}
      {...props}
    />
  );
}

function EmptyContent({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="empty-content"
      className={cn(
        textVariants({ size: "xs" }),
        "flex w-full max-w-sm min-w-0 flex-col items-center gap-3 text-balance",
        className,
      )}
      {...props}
    />
  );
}

export {
  Empty,
  EmptyHeader,
  EmptyTitle,
  EmptyDescription,
  EmptyContent,
  EmptyMedia,
  EmptyArt,
  emptyArt,
};
