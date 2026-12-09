import { useCallback, useEffect, useState } from "react";

/**
 * Copy text to the clipboard. `copied` is true for two seconds after a successful copy, so a
 * button can swap its icon for a check. Shared by CodeBlock and CopyField.
 */
export function useCopy(resetAfter = 2000) {
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    if (!copied) return;
    const t = setTimeout(() => setCopied(false), resetAfter);
    return () => clearTimeout(t);
  }, [copied, resetAfter]);

  const copy = useCallback((text: string) => {
    return navigator.clipboard.writeText(text).then(
      () => {
        setCopied(true);
        return true;
      },
      () => {
        setCopied(false);
        return false;
      },
    );
  }, []);

  return { copied, copy };
}
