import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { RouterProvider } from "@tanstack/react-router";
import { afterEach, describe, expect, it } from "vitest";

import { colorTokens } from "../src/design/color-tokens";
import { designNav } from "../src/design/nav";
import { getRouter } from "../src/router";

afterEach(cleanup);

// jsdom does not implement scrolling, and the router scrolls on every navigation.
window.scrollTo = () => undefined;

/** Loads `path` in the real router and renders the site at it, as the browser would. */
async function renderAt(path: string) {
  const router = getRouter();
  await router.navigate({ to: path });
  render(<RouterProvider router={router} />);
  return router;
}

describe("home page", () => {
  it("shows one sentence and links to GitHub and the design guidelines", async () => {
    await renderAt("/");
    expect(
      screen.getByText(
        "Haku is an open-source platform that makes creating and managing email infrastructure as simple as creating a database or deploying an application.",
      ),
    ).toBeTruthy();
    expect(screen.getByRole("link", { name: "GitHub" }).getAttribute("href")).toBe(
      "https://github.com/hotkeyemail/haku",
    );
    expect(screen.getByRole("link", { name: "Design guidelines" }).getAttribute("href")).toBe(
      "/design",
    );
  });
});

describe("header", () => {
  it("links the lockup to home on every page", async () => {
    await renderAt("/design");
    expect(screen.getByRole("link", { name: "haku." }).getAttribute("href")).toBe("/");
  });

  it("starts in dark mode and switches to light, naming the theme it switches to", async () => {
    await renderAt("/");
    expect(document.documentElement.classList.contains("dark")).toBe(true);
    const toggle = screen.getByRole("button", { name: "Switch to light theme" });
    fireEvent.click(toggle);
    expect(document.documentElement.classList.contains("dark")).toBe(false);
    fireEvent.click(screen.getByRole("button", { name: "Switch to dark theme" }));
    expect(document.documentElement.classList.contains("dark")).toBe(true);
  });
});

describe("design section", () => {
  it("renders the overview from MDX and marks its sidebar entry as the current page", async () => {
    await renderAt("/design");
    expect(screen.getByRole("heading", { level: 1, name: "Overview" })).toBeTruthy();
    expect(screen.getByRole("link", { name: "Overview" }).getAttribute("aria-current")).toBe(
      "page",
    );
  });

  it("lists the foundations in sidebar order", async () => {
    await renderAt("/design");
    const sidebar = screen.getByRole("navigation", { name: "Design guidelines" });
    const titles = within(sidebar)
      .getAllByRole("link")
      .map((link) => link.textContent);
    expect(titles.slice(0, 8)).toEqual([
      "Brand",
      "Overview",
      "Colors",
      "Typography",
      "Icons",
      "Density and spacing",
      "Glow",
      "Words",
    ]);
  });

  it.each(designNav.flatMap((group) => group.items))(
    "renders $title at $to without throwing",
    async ({ to }) => {
      const router = await renderAt(to);
      expect(router.state.location.pathname).toBe(to);
      expect(router.state.matches.map((match) => match.status)).not.toContain("error");
      expect(screen.getByRole("heading", { level: 1 })).toBeTruthy();
    },
  );
});

describe("brand page", () => {
  it("offers logo.svg for download and says clear space and minimum size are not decided", async () => {
    await renderAt("/design/brand");
    const download = screen.getByRole("link", { name: "Download logo.svg" });
    expect(download.getAttribute("href")).toBe("/brand/logo.svg");
    expect(download.hasAttribute("download")).toBe(true);
    expect(screen.getByText(/clear space and minimum size are not yet decided/i)).toBeTruthy();
    expect(screen.getByRole("link", { name: "#175" }).getAttribute("href")).toBe(
      "https://github.com/hotkeyemail/haku/issues/175",
    );
  });
});

describe("colors page", () => {
  it("shows every colour token in dark and light, with its meaning", async () => {
    await renderAt("/design/colors");
    const table = screen.getByRole("table", { name: "Colour tokens" });
    expect(within(table).getByRole("columnheader", { name: "Dark" })).toBeTruthy();
    expect(within(table).getByRole("columnheader", { name: "Light (provisional)" })).toBeTruthy();
    expect(within(table).getAllByRole("rowheader")).toHaveLength(colorTokens.length);
    for (const token of colorTokens) {
      const row = within(table).getByRole("rowheader", { name: token.name }).closest("tr");
      expect(row?.textContent).toContain(token.meaning);
      expect(row?.querySelectorAll("td")).toHaveLength(3);
    }
  });

  it("labels light mode as provisional and links to #166", async () => {
    await renderAt("/design/colors");
    expect(screen.getByRole("link", { name: "#166" }).getAttribute("href")).toBe(
      "https://github.com/hotkeyemail/haku/issues/166",
    );
  });
});

describe("typography page", () => {
  it("shows the five text sizes and every tone of Text", async () => {
    await renderAt("/design/typography");
    for (const size of ["xs", "sm", "base", "lg", "2xl"]) {
      expect(screen.getByText(size, { exact: true })).toBeTruthy();
    }
    for (const tone of [
      "foreground",
      "muted",
      "inverse",
      "success",
      "warning",
      "destructive",
      "info",
    ]) {
      expect(screen.getByText(tone, { exact: true })).toBeTruthy();
    }
  });
});

describe("icons page", () => {
  it("names the icon library and shows icons in the colour of their text", async () => {
    await renderAt("/design/icons");
    expect(screen.getByText(/Remix Icon/)).toBeTruthy();
    expect(screen.getByText(/Icons take the colour of the text around them\./)).toBeTruthy();
  });
});

describe("spacing page", () => {
  it("states the single medium density and the sizing step above shadcn", async () => {
    await renderAt("/design/spacing");
    expect(screen.getByRole("heading", { level: 2, name: "Density" })).toBeTruthy();
    expect(screen.getByRole("heading", { level: 2, name: "Sizing" })).toBeTruthy();
    expect(screen.getByRole("heading", { level: 2, name: "Spacing" })).toBeTruthy();
    expect(screen.getByText(/112\.5%/)).toBeTruthy();
  });
});

describe("glow page", () => {
  it("says where glow is allowed and where it is not", async () => {
    await renderAt("/design/glow");
    expect(screen.getByRole("heading", { level: 2, name: "Where glow is allowed" })).toBeTruthy();
    expect(screen.getByRole("heading", { level: 2, name: "Where glow is not" })).toBeTruthy();
  });
});

describe("words page", () => {
  it("covers sentence case, uppercase headings, error wording and glossary terms", async () => {
    await renderAt("/design/words");
    for (const name of ["Sentence case", "Headings", "Error wording", "Glossary terms"]) {
      expect(screen.getByRole("heading", { level: 2, name })).toBeTruthy();
    }
    expect(screen.getByRole("link", { name: "GLOSSARY.md" }).getAttribute("href")).toBe(
      "https://github.com/hotkeyemail/haku/blob/main/GLOSSARY.md",
    );
  });
});
