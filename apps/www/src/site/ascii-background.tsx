import { useEffect, useRef } from "react";
import { Text } from "@haku/ui/components/text";
import { usePrefersReducedMotion } from "@haku/ui/lib/dither/motion";

/** The characters of the field, from its faintest to its densest. */
const ramp = ["·", ":", "-", "=", "+", "@"];
/** The size of one character cell in CSS pixels, and of the glyph drawn in it. */
const cell = { width: 14, height: 20, font: 12 };
/** The field drifts slowly, so a low frame rate is enough and costs little. */
const frameMs = 1000 / 12;

/** The strength of the field at a cell and a time, from 0 to 1: three slow waves summed. */
function wave(column: number, row: number, time: number) {
  const sum =
    Math.sin(column * 0.16 + time * 0.5) +
    Math.sin(row * 0.31 - time * 0.35) +
    Math.sin((column + row) * 0.09 + time * 0.2);
  return (sum + 3) / 6;
}

/** Thins the field out towards the centre of the area, where the callout sits. */
function clearing(x: number, y: number) {
  const distance = Math.hypot((x - 0.5) * 2, (y - 0.5) * 2);
  return Math.min(1, Math.max(0, distance - 0.35));
}

/** Draws the field at `time` seconds in the canvas's own text colour and font. */
function draw(canvas: HTMLCanvasElement, context: CanvasRenderingContext2D, time: number) {
  const { clientWidth: width, clientHeight: height } = canvas;
  const scale = window.devicePixelRatio;
  if (canvas.width !== width * scale || canvas.height !== height * scale) {
    canvas.width = width * scale;
    canvas.height = height * scale;
  }
  const style = getComputedStyle(canvas);
  context.setTransform(scale, 0, 0, scale, 0, 0);
  context.clearRect(0, 0, width, height);
  context.font = `${cell.font}px ${style.fontFamily}`;
  context.fillStyle = style.color;
  for (let row = 0; row * cell.height < height; row += 1) {
    for (let column = 0; column * cell.width < width; column += 1) {
      const strength = wave(column, row, time);
      // Only the crests are drawn, so the field is mostly empty space.
      if (strength < 0.55) continue;
      const x = column * cell.width;
      const y = (row + 1) * cell.height;
      context.globalAlpha = clearing(x / width, y / height);
      const step = Math.floor(((strength - 0.55) / 0.45) * ramp.length);
      context.fillText(ramp[Math.min(step, ramp.length - 1)] ?? "·", x, y);
    }
  }
}

/**
 * A slow field of ASCII characters behind the content of its positioned parent. It is decoration,
 * so assistive technology skips it. Under reduced motion it draws one still frame. It redraws when
 * it is resized, and when the theme class on `<html>` changes its colour.
 */
export function AsciiBackground() {
  const ref = useRef<HTMLCanvasElement>(null);
  const reducedMotion = usePrefersReducedMotion();

  useEffect(() => {
    const canvas = ref.current;
    const context = canvas?.getContext("2d");
    if (!canvas || !context) return;

    let time = 0;
    let frame = 0;
    let last = 0;
    const paint = () => draw(canvas, context, time);
    const tick = (now: number) => {
      frame = requestAnimationFrame(tick);
      if (now - last < frameMs) return;
      last = now;
      time = now / 1000;
      paint();
    };

    paint();
    if (!reducedMotion) frame = requestAnimationFrame(tick);

    const resize = new ResizeObserver(paint);
    resize.observe(canvas);
    const theme = new MutationObserver(paint);
    theme.observe(document.documentElement, { attributeFilter: ["class"] });
    return () => {
      cancelAnimationFrame(frame);
      resize.disconnect();
      theme.disconnect();
    };
  }, [reducedMotion]);

  return (
    <Text
      render={<div />}
      tone="muted"
      aria-hidden="true"
      className="pointer-events-none absolute inset-0 -z-10 opacity-50"
    >
      <canvas ref={ref} className="size-full" />
    </Text>
  );
}
