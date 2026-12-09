import { useEffect, useState } from "react";
import { cn } from "cn";

const FRAMES = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

/** Braille spinner. Holds still on one frame when the user prefers reduced motion. */
function Spinner({ className, ...props }: React.ComponentProps<"output">) {
  const [frame, setFrame] = useState(0);
  useEffect(() => {
    if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    const id = setInterval(() => setFrame((f) => (f + 1) % FRAMES.length), 90);
    return () => clearInterval(id);
  }, []);
  return (
    <output
      data-slot="spinner"
      aria-label="Loading"
      className={cn("inline-block w-ch text-center leading-none", className)}
      {...props}
    >
      {FRAMES[frame]}
    </output>
  );
}

export { Spinner };
