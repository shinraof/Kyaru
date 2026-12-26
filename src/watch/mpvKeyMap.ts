/**
 * Converts a browser KeyboardEvent into an mpv `keypress` key name
 * (used to forward unbound player hotkeys like Videoclip's `c`/`s`/`e`
 * and SponsorBlock's `g`/`G`/`h`/`H` into embedded `libmpv`).
 */
export function keyboardEventToMpvKey(
  e: Pick<KeyboardEvent, "key" | "ctrlKey" | "altKey" | "metaKey" | "shiftKey">,
): string | null {
  if (e.metaKey) return null;
  const k = e.key;
  if (
    !k ||
    k === "Shift" ||
    k === "Control" ||
    k === "Alt" ||
    k === "Meta" ||
    k === "CapsLock" ||
    k === "Dead" ||
    k === "Process"
  ) {
    return null;
  }

  let base: string | null = null;
  if (k.length === 1) {
    if (k === " ") {
      base = "SPACE";
    } else if (k === "#") {
      base = "SHARP";
    } else {
      base = k;
    }
  } else {
    const specialMap: Record<string, string> = {
      Escape: "ESC",
      Enter: "ENTER",
      Backspace: "BS",
      Tab: "TAB",
      Delete: "DEL",
      Insert: "INS",
      Home: "HOME",
      End: "END",
      PageUp: "PGUP",
      PageDown: "PGDWN",
      ArrowUp: "UP",
      ArrowDown: "DOWN",
      ArrowLeft: "LEFT",
      ArrowRight: "RIGHT",
    };
    if (specialMap[k]) {
      base = specialMap[k];
    } else if (/^F([1-9]|1[0-2])$/.test(k)) {
      base = k;
    }
  }

  if (!base) return null;

  const mods: string[] = [];
  if (e.ctrlKey) mods.push("Ctrl");
  if (e.altKey) mods.push("Alt");
  // Single printable characters already encode Shift (e.g. 'G', 'H', '?');
  // only prefix Shift+ for named special keys (e.g. Shift+TAB).
  if (e.shiftKey && base.length > 1) {
    mods.push("Shift");
  }

  return mods.length > 0 ? `${mods.join("+")}+${base}` : base;
}
