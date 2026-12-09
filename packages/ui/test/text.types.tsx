import { Text } from "@haku/ui/components/text";

// Checked by `bun run typecheck`: each `@ts-expect-error` fails the build if the line compiles.
export const typeTests = [
  // @ts-expect-error a heading needs a level
  <Text variant="heading">Title</Text>,
  // @ts-expect-error a kicker needs a level
  <Text variant="kicker">Section</Text>,
  // @ts-expect-error levels stop at 6
  <Text variant="heading" level={7}>
    Title
  </Text>,
  // @ts-expect-error only headings and kickers take a level
  <Text variant="body" level={2}>
    Text
  </Text>,
  // @ts-expect-error the default variant is body, which takes no level
  <Text level={2}>Text</Text>,
  <Text variant="heading" level={1}>
    Fine
  </Text>,
  <Text>Fine</Text>,
];
