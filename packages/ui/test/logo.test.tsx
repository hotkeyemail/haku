import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import { Logo } from "@haku/ui/components/logo";

afterEach(cleanup);

describe("Logo", () => {
  it("draws the mark filled with the current text colour", () => {
    const { container } = render(<Logo />);
    const svg = container.querySelector("svg");
    expect(svg?.getAttribute("fill")).toBe("currentColor");
    expect(svg?.querySelector("path")?.getAttribute("fill")).toBeNull();
  });

  it("is hidden from assistive technology by default", () => {
    const { container } = render(<Logo />);
    expect(container.querySelector("svg")?.getAttribute("aria-hidden")).toBe("true");
    expect(screen.queryByRole("img")).toBeNull();
  });

  it("exposes its name as an image when labelled", () => {
    render(<Logo label="Haku" />);
    expect(screen.getByRole("img", { name: "Haku" }).tagName.toLowerCase()).toBe("svg");
  });

  it("passes the caller's size through", () => {
    const { container } = render(<Logo className="size-6" />);
    expect(container.querySelector("svg")?.classList.contains("size-6")).toBe(true);
  });
});
