/**
 * Formats the OS window title while enforcing CachyOS/Hyprland windowrules.lua invariants:
 * - Never start with "Library" (windowrules.lua forces `^(File Upload|Choose wallpaper|Library)(.*)$` to float)
 * - Never contain "dialog" (windowrules.lua forces `^(.*dialog.*)$` to float)
 */
export function formatWindowTitle(viewLabel?: string): string {
  if (!viewLabel) {
    return "Kyaru";
  }
  const sanitized = viewLabel
    .replace(/dialog/gi, "")
    .replace(/\s+/g, " ")
    .trim();

  if (!sanitized) {
    return "Kyaru";
  }

  return `Kyaru — ${sanitized}`;
}
