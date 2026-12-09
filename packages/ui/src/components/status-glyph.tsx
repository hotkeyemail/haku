import { cn } from "cn";
import { Spinner } from "@haku/ui/components/spinner";

type Kind = "success" | "error" | "warning" | "info" | "neutral" | "loading";

/** The mark for each kind: one character in brackets, three wide for all. */
const STATUS_GLYPHS = {
  success: "✓",
  error: "×",
  warning: "!",
  info: "i",
  neutral: "·",
  loading: "·",
} as const satisfies Record<Kind, string>;

const STATUS_GLYPH_COLORS = {
  success: "text-success",
  error: "text-destructive",
  warning: "text-warning",
  info: "text-info",
  neutral: "text-muted-foreground",
  loading: "text-warning",
} as const satisfies Record<Kind, string>;

/**
 * A state drawn as a bracketed mark, such as `[✓]` or `[!]`, coloured by kind. `loading`
 * puts a braille Spinner in the brackets. Shared by Alert, Toast and StatusMark.
 */
function StatusGlyph({ kind, className, ...props }: React.ComponentProps<"span"> & { kind: Kind }) {
  return (
    <span
      aria-hidden
      data-slot="status-glyph"
      data-kind={kind}
      className={cn(
        "inline-flex shrink-0 items-center font-mono text-xs leading-none whitespace-nowrap",
        STATUS_GLYPH_COLORS[kind],
        className,
      )}
      {...props}
    >
      [
      {kind === "loading" ? (
        <Spinner aria-hidden aria-label={undefined} role={undefined} />
      ) : (
        STATUS_GLYPHS[kind]
      )}
      ]
    </span>
  );
}

export { StatusGlyph, STATUS_GLYPHS, STATUS_GLYPH_COLORS, type Kind as StatusGlyphKind };
