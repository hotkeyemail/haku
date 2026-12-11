import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuTrigger,
} from "@haku/ui/components/context-menu";

afterEach(cleanup);

function Menu({ onPick = () => undefined }: { onPick?: () => void }) {
  return (
    <ContextMenu>
      <ContextMenuTrigger>Logo</ContextMenuTrigger>
      <ContextMenuContent>
        <ContextMenuItem onClick={onPick}>Copy logo as SVG</ContextMenuItem>
        <ContextMenuItem>Design guidelines</ContextMenuItem>
      </ContextMenuContent>
    </ContextMenu>
  );
}

describe("ContextMenu", () => {
  it("opens on a context-menu event and exposes its items as menu items", async () => {
    render(<Menu />);
    expect(screen.queryByRole("menu")).toBeNull();

    fireEvent.contextMenu(screen.getByText("Logo"));

    expect(await screen.findByRole("menu")).toBeTruthy();
    expect(screen.getAllByRole("menuitem").map((item) => item.textContent)).toEqual([
      "Copy logo as SVG",
      "Design guidelines",
    ]);
  });

  it("moves between items with the arrow keys", async () => {
    render(<Menu />);
    fireEvent.contextMenu(screen.getByText("Logo"));
    const menu = await screen.findByRole("menu");

    fireEvent.keyDown(menu, { key: "ArrowDown" });
    expect(document.activeElement?.textContent).toBe("Copy logo as SVG");

    fireEvent.keyDown(document.activeElement!, { key: "ArrowDown" });
    expect(document.activeElement?.textContent).toBe("Design guidelines");
  });

  it("selects the focused item with Enter", async () => {
    const onPick = vi.fn();
    render(<Menu onPick={onPick} />);
    fireEvent.contextMenu(screen.getByText("Logo"));
    const menu = await screen.findByRole("menu");

    fireEvent.keyDown(menu, { key: "ArrowDown" });
    fireEvent.keyDown(document.activeElement!, { key: "Enter" });

    expect(onPick).toHaveBeenCalledTimes(1);
  });
});
