import type { ReactNode } from "react";
import { CodeBlock } from "@haku/ui/components/code-block";
import { Text } from "@haku/ui/components/text";

/**
 * A live demo, with the exact source that renders it beneath. `source` is the demo module's text,
 * imported with Vite's `?raw`, so the code shown is the code that runs.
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
    <div className="flex flex-col gap-2">
      <Text variant="caption">{label}</Text>
      <div className="flex flex-wrap items-center gap-4 border border-border p-4 sm:p-6">
        {children}
      </div>
      <CodeBlock code={source} language="tsx" />
    </div>
  );
}
