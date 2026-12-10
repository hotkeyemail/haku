import { useLocation } from "@tanstack/react-router";

/** Whether the reader is in the design section. */
export function useInDesign(): boolean {
  // Match the path segment, so /designer is not the design section.
  return useLocation({
    select: (location) =>
      location.pathname === "/design" || location.pathname.startsWith("/design/"),
  });
}
