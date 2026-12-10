import { CodeBlock } from "@haku/ui/components/code-block";

export function CodeBlockShell() {
  return (
    <div className="w-full">
      <CodeBlock language="bash" code="bun run --filter @haku/www dev" />
    </div>
  );
}
