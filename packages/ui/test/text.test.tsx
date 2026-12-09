import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import { Text } from "@haku/ui/components/text";

afterEach(cleanup);

describe("Text", () => {
  it("renders a heading of the given level as that h element", () => {
    render(
      <Text variant="heading" level={2}>
        Title
      </Text>,
    );
    expect(screen.getByRole("heading", { level: 2, name: "Title" }).tagName).toBe("H2");
  });

  it("renders a kicker as a heading too", () => {
    render(
      <Text variant="kicker" level={4}>
        Section
      </Text>,
    );
    expect(screen.getByRole("heading", { level: 4 }).tagName).toBe("H4");
  });

  it("renders body as a p", () => {
    render(<Text>Running text</Text>);
    expect(screen.getByText("Running text").tagName).toBe("P");
  });

  it("renders code as code", () => {
    render(<Text variant="code">a@b.c</Text>);
    expect(screen.getByText("a@b.c").tagName).toBe("CODE");
  });

  it("lets render override the element", () => {
    render(
      <Text variant="caption" render={<small />}>
        Fine print
      </Text>,
    );
    expect(screen.getByText("Fine print").tagName).toBe("SMALL");
  });
});
