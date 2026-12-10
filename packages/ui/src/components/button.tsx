import { Button as ButtonPrimitive } from "@base-ui/react/button";
import { cva, type VariantProps } from "class-variance-authority";
import { cn } from "cn";
import { textVariants } from "@haku/ui/components/text";

const buttonVariants = cva(
  [
    textVariants({ size: "xs" }),
    "group/button inline-flex shrink-0 items-center justify-center border border-transparent bg-clip-padding font-medium whitespace-nowrap transition-all outline-none motion-reduce:transition-none select-none focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-offset-2 focus-visible:outline-ring active:not-aria-[haspopup]:translate-y-px motion-reduce:active:translate-y-0 disabled:pointer-events-none disabled:opacity-50 aria-invalid:border-destructive svg-inert svg-4",
  ],
  {
    variants: {
      variant: {
        // Primary action: solid, with the one control glow the guidelines allow.
        default: cn(textVariants({ tone: "inverse" }), "bg-primary glow-hover hover:bg-primary/90"),
        // The secondary button: side brackets that close into a frame on hover.
        outline: cn(textVariants({ tone: "foreground" }), "bracket"),
        destructive: cn(textVariants({ tone: "destructive" }), "bracket bracket-destructive"),
        // A text link: dotted underline, pointer cursor, nothing else.
        link: cn(
          textVariants({ tone: "foreground" }),
          "cursor-pointer underline decoration-dotted decoration-1 underline-offset-4",
        ),
      },
      size: {
        default: "h-9 gap-2 px-4 has-data-[icon=inline-end]:pr-3 has-data-[icon=inline-start]:pl-3",
        xs: "h-6 gap-1 px-2 has-data-[icon=inline-end]:pr-1.5 has-data-[icon=inline-start]:pl-1.5 svg-3",
        sm: "h-7 gap-1 px-3 has-data-[icon=inline-end]:pr-1.5 has-data-[icon=inline-start]:pl-1.5 svg-4",
        lg: "h-10 gap-2 px-4 has-data-[icon=inline-end]:pr-4 has-data-[icon=inline-start]:pl-4",
        icon: "size-9",
        "icon-xs": "size-6 svg-3",
        "icon-sm": "size-7",
        "icon-lg": "size-10",
      },
    },
    compoundVariants: [
      {
        variant: "link",
        className:
          "h-auto border-0 p-0 has-data-[icon=inline-end]:pr-0 has-data-[icon=inline-start]:pl-0",
      },
    ],
    defaultVariants: {
      variant: "default",
      size: "default",
    },
  },
);

function Button({
  className,
  variant = "default",
  size = "default",
  ...props
}: ButtonPrimitive.Props & VariantProps<typeof buttonVariants>) {
  return (
    <ButtonPrimitive
      data-slot="button"
      className={cn(buttonVariants({ variant, size, className }))}
      {...props}
    />
  );
}

export { Button, buttonVariants };
