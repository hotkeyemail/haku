import type { ReactNode } from "react";
import { CodeBlock } from "@haku/ui/components/code-block";
import {
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
} from "@haku/ui/components/collapsible";

/**
 * A live demo in a frame, with the exact source that renders it behind "Show code". `source` is the
 * demo module's text, imported with Vite's `?raw`, so the code shown is the code that runs. `label`
 * tells one demo's toggle from another's; the heading above the frame is what the reader sees.
 */
export function Demo({
  label,
  source,
  children,
}: {
  label: string;
  source: string;
  children: ReactNode;
}) {
  return (
    <div data-slot="demo" className="border border-border">
      <div className="flex flex-wrap items-center gap-4 p-4 sm:p-6">{children}</div>
      <div className="border-t border-border">
        <Code label={label} code={source} />
      </div>
    </div>
  );
}

/** Source on its own, such as an example's file, behind "Show code". */
export function Source({ code, filename }: { code: string; filename: string }) {
  return (
    <div className="border border-border">
      <Code label={filename} code={code} filename={filename} />
    </div>
  );
}

/** The closed-by-default code under a frame. The block mounts, and is highlighted, once opened. */
function Code({ label, code, filename }: { label: string; code: string; filename?: string }) {
  return (
    <Collapsible>
      <CollapsibleTrigger aria-label={`Show code for ${label}`} className="w-full px-4 py-3">
        Show code
      </CollapsibleTrigger>
      <CollapsibleContent>
        <CodeBlock
          code={code}
          language="tsx"
          className="border-0 border-t"
          {...(filename !== undefined && { filename })}
        />
      </CollapsibleContent>
    </Collapsible>
  );
}
