import { textVariants } from "@haku/ui/components/text";
import { cn } from "cn";
import {
  StatusGlyph,
  STATUS_GLYPH_COLORS,
  type StatusGlyphKind,
} from "@haku/ui/components/status-glyph";

type State = "ok" | "pending" | "failing" | "info";

const kind: Record<State, StatusGlyphKind> = {
  ok: "success",
  pending: "loading",
  failing: "error",
  info: "info",
};

/** Inline state: a bracketed mark such as `[✓]` (a spinner in brackets while pending) and an optional word. */
function StatusMark({
  state,
  className,
  children,
  ...props
}: React.ComponentProps<"span"> & { state: State }) {
  return (
    <span
      data-slot="status-mark"
      data-state={state}
      className={cn(
        textVariants({ size: "xs" }),
        "inline-flex items-center gap-2",
        STATUS_GLYPH_COLORS[kind[state]],
        className,
      )}
      {...props}
    >
      <StatusGlyph kind={kind[state]} />
      {children}
    </span>
  );
}

export { StatusMark, type State as StatusMarkState };
