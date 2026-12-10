import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import {
  Outlet,
  RouterProvider,
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
} from "@tanstack/react-router";
import { afterEach, describe, expect, it, vi } from "vitest";

import { SiteHeader } from "../src/site/header";
import { ThemeProvider } from "../src/site/theme";

afterEach(cleanup);

// jsdom does not implement scrolling, and the router scrolls on every navigation.
window.scrollTo = () => undefined;

/**
 * The header in a router of its own. The site's root route also renders the document shell, and
 * a second context menu opened after that shell hangs jsdom, so the logo menu is tested here
 * without it. The lockup, its menu and the links are the same components the site uses.
 */
async function renderHeaderAt(path: string) {
  const root = createRootRoute({
    component: () => (
      <ThemeProvider>
        <SiteHeader />
        <Outlet />
      </ThemeProvider>
    ),
  });
  const pages = ["/", "/design", "/designer", "/design/components/text"].map((to) =>
    createRoute({ getParentRoute: () => root, path: to, component: () => <p>{to}</p> }),
  );
  const router = createRouter({
    routeTree: root.addChildren(pages),
    history: createMemoryHistory({ initialEntries: [path] }),
  });
  await router.load();
  render(<RouterProvider router={router} />);
  return router;
}

/** Sets the text colour of the document the way the theme does: `body` is `text-foreground`. */
function stubThemeTokens() {
  const style = document.createElement("style");
  style.textContent = "body { color: #111111; } .dark body { color: #eeeeee; }";
  document.head.append(style);
  return () => style.remove();
}

function stubClipboard() {
  const writeText = vi.fn((_text: string) => Promise.resolve());
  Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
  return writeText;
}

/** Right-clicks the lockup, which the menu is attached to, and returns the open menu items. */
async function openLogoMenu() {
  // The lockup reads DESIGN in the design section and HAKU. everywhere else.
  fireEvent.contextMenu(screen.getByRole("link", { name: /^(HAKU\.|DESIGN)$/ }));
  return screen.findAllByRole("menuitem");
}

describe("logo menu", () => {
  it("copies the mark as SVG filled with the current theme's foreground", async () => {
    const removeTokens = stubThemeTokens();
    const writeText = stubClipboard();
    await renderHeaderAt("/");

    const items = await openLogoMenu();
    const copy = items.find((item) => item.textContent === "Copy logo as SVG");
    if (copy === undefined) throw new Error("the logo menu has no copy item");
    fireEvent.click(copy);

    await waitFor(() => expect(writeText).toHaveBeenCalledTimes(1));
    const [copied] = writeText.mock.calls[0] ?? [];
    if (copied === undefined) throw new Error("nothing was copied");
    const svg = new DOMParser().parseFromString(copied, "image/svg+xml");
    expect(svg.documentElement.tagName).toBe("svg");
    // The path takes the resolved dark foreground; the root keeps its own fill of none.
    expect(svg.querySelector("path")?.getAttribute("fill")).toBe("rgb(238, 238, 238)");
    expect(svg.documentElement.getAttribute("fill")).toBe("none");
    removeTokens();
  });

  it("offers Design guidelines, which goes to /design", async () => {
    const router = await renderHeaderAt("/");
    await openLogoMenu();
    const item = screen.getByRole("menuitem", { name: "Design guidelines" });
    expect(item.getAttribute("href")).toBe("/design");
    fireEvent.click(item);
    await waitFor(() => expect(router.state.location.pathname).toBe("/design"));
  });

  it("does not read /designer as the design section", async () => {
    await renderHeaderAt("/designer");
    await openLogoMenu();
    expect(screen.getByRole("menuitem", { name: "Design guidelines" }).getAttribute("href")).toBe(
      "/design",
    );
  });

  it("reads Home on /design and goes to /", async () => {
    const router = await renderHeaderAt("/design/components/text");
    await openLogoMenu();
    const item = screen.getByRole("menuitem", { name: "Home" });
    expect(item.getAttribute("href")).toBe("/");
    fireEvent.click(item);
    await waitFor(() => expect(router.state.location.pathname).toBe("/"));
  });

  it("gives every item an icon that stays out of its name", async () => {
    await renderHeaderAt("/");
    const items = await openLogoMenu();
    expect(items).toHaveLength(2);
    for (const item of items) {
      expect(item.querySelector("svg")?.getAttribute("aria-hidden")).toBe("true");
    }
  });

  it("still takes a left click on the logo home", async () => {
    const router = await renderHeaderAt("/design");
    fireEvent.click(screen.getByRole("link", { name: "DESIGN" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/"));
  });
});
