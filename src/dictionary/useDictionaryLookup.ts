import { useCallback, useState } from "react";
import type { DictionaryPopupContext } from "./DictionaryPopup";

export function useDictionaryLookup() {
  const [popupContext, setPopupContext] = useState<DictionaryPopupContext | null>(null);

  const openLookup = useCallback((ctx: DictionaryPopupContext) => {
    const clean = ctx.query.trim();
    if (!clean) return;
    setPopupContext({ ...ctx, query: clean });
  }, []);

  const closeLookup = useCallback(() => {
    setPopupContext(null);
  }, []);

  return {
    popupContext,
    openLookup,
    closeLookup,
  };
}
