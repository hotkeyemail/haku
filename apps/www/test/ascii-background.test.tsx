import { cleanup, render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { AsciiBackground } from "../src/site/ascii-background";

/** jsdom has no canvas, media queries or ResizeObserver. These stand-ins record what is drawn. */
const fillText = vi.fn();

function preferReducedMotion(reduce: boolean) {
  vi.stubGlobal("matchMedia", () => ({
    matches: reduce,
    addEventListener: () => undefined,
    removeEventListener: () => undefined,
  }));
}

beforeEach(() => {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      disconnect() {}
    },
  );
  const context = { setTransform: vi.fn(), clearRect: vi.fn(), fillText };
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(
    context as unknown as ReturnType<HTMLCanvasElement["getContext"]>,
  );
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(280);
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(200);
});

afterEach(() => {
  cleanup();
  fillText.mockClear();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("ASCII background", () => {
  it("is hidden from assistive technology", () => {
    preferReducedMotion(false);
    const { container } = render(<AsciiBackground />);
    expect(container.querySelector("canvas")?.closest('[aria-hidden="true"]')).toBeTruthy();
  });

  it("animates when motion is welcome", () => {
    preferReducedMotion(false);
    const requested = vi.fn(() => 1);
    vi.stubGlobal("requestAnimationFrame", requested);
    vi.stubGlobal("cancelAnimationFrame", () => undefined);
    render(<AsciiBackground />);
    expect(requested).toHaveBeenCalled();
  });

  it("draws one still frame under reduced motion", () => {
    preferReducedMotion(true);
    const requested = vi.fn(() => 1);
    vi.stubGlobal("requestAnimationFrame", requested);
    vi.stubGlobal("cancelAnimationFrame", () => undefined);
    render(<AsciiBackground />);
    expect(fillText).toHaveBeenCalled();
    expect(requested).not.toHaveBeenCalled();
  });
});
