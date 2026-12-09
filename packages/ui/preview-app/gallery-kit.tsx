// Shared layout for the playground's documented pages (components and blocks).
import { CodeBlock } from "@haku/ui/components/code-block";
import { Text } from "@haku/ui/components/text";

export const slug = (s: string) => s.toLowerCase().replace(/[^a-z]+/g, "-");

/** Zero-padded position of `name` in `list`: 01, 02, ... */
export const numberOf = (list: readonly string[], name: string) =>
  String(list.indexOf(name) + 1).padStart(2, "0");

/** A `Doc` for one page: name, when to use it, where to import it, then its examples. */
export function makeDoc<T extends string>(list: readonly T[]) {
  return function Doc({
    name,
    use,
    imports,
    children,
  }: {
    name: T;
    use: string;
    imports: string[];
    children: React.ReactNode;
  }) {
    return (
      <section
        id={slug(name)}
        className="flex scroll-mt-24 md:scroll-mt-14 flex-col gap-6 border-t border-border pt-10"
      >
        <header className="flex flex-col gap-3">
          <Text variant="kicker" size="sm" render={<h2 />} className="flex gap-3">
            <Text variant="label" size="sm" className="tabular-nums">
              {numberOf(list, name)}
            </Text>
            {name}
          </Text>
          <Text variant="muted" render={<p />} className="max-w-xl">
            {use}
          </Text>
          <div className="flex min-w-0 flex-col gap-1">
            {imports.map((i) => (
              <CodeBlock key={i} code={i} bare className="w-fit max-w-full" />
            ))}
          </div>
        </header>
        <div className="flex flex-col gap-6">{children}</div>
      </section>
    );
  };
}

/** A labelled example inside a section. */
export function Example({
  label,
  children,
  className,
}: {
  label: string;
  children: React.ReactNode;
  className?: string;
}) {
  return (
    <figure className="flex flex-col gap-2">
      <Text variant="caption" render={<figcaption />}>
        {label}
      </Text>
      <div
        className={`border border-border p-4 sm:p-6 ${className ?? "flex flex-wrap items-center gap-4"}`}
      >
        {children}
      </div>
    </figure>
  );
}
