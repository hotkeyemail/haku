import { ConsoleDemo } from "../../examples/console";

export function ConsoleShell() {
  // The shell's sidebar is fixed. A transformed box holds it, and the inner box scrolls the page.
  return (
    <div className="h-stage w-full transform-gpu overflow-hidden border border-border">
      <div className="h-full overflow-y-auto">
        <ConsoleDemo />
      </div>
    </div>
  );
}
