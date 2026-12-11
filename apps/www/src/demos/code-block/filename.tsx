import { CodeBlock } from "@haku/ui/components/code-block";

export function CodeBlockFilename() {
  return (
    <div className="w-full">
      <CodeBlock
        filename="Add a domain"
        language="typescript"
        lineNumbers
        code={`const domain = await haku.domains.create({
  name: "example.com",
  verify: true,
});`}
      />
    </div>
  );
}
