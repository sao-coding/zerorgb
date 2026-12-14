import { useCallback, useEffect, useRef, useState } from "react";

/**
 * Local editing state backed by a source of truth (the device snapshot in the store).
 *
 * - `draft` follows `source` whenever it changes and the user is not mid-edit.
 * - `edit()` applies a change optimistically and marks the editor busy; once `holdMs` of quiet
 *   passes the draft is reconciled back to the latest `source` (so failed/rejected writes revert).
 * - `edit(next, { settle: false })` keeps the draft until the next edit (used for incomplete input
 *   that was not sent, e.g. "media" chosen but no file yet).
 * - `enabled: false` disables syncing (editors with no backing state).
 */
export function useSyncedDraft<T>(source: T, opts: { holdMs?: number; enabled?: boolean } = {}) {
  const { holdMs = 500, enabled = true } = opts;
  const [draft, setDraft] = useState<T>(source);
  const sourceRef = useRef(source);
  const busyUntil = useRef(0);
  const unsettled = useRef(false);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const sig = JSON.stringify(source);

  // Declared before the reconcile effect, so reconcile always reads the latest source.
  useEffect(() => {
    sourceRef.current = source;
  });

  const reconcile = useCallback(function reconcileNow() {
    if (unsettled.current) return;
    const wait = busyUntil.current - Date.now();
    clearTimeout(timer.current);
    if (wait > 0) {
      timer.current = setTimeout(reconcileNow, wait);
      return;
    }
    setDraft(sourceRef.current);
  }, []);

  // `sig` is the content key of `source`: callers rebuild `source` on every render.
  useEffect(() => {
    if (enabled) reconcile();
    // oxlint-disable-next-line react/exhaustive-effect-dependencies
  }, [sig, enabled, reconcile]);
  useEffect(() => () => clearTimeout(timer.current), []);

  const edit = useCallback(
    (next: T, o: { settle?: boolean } = {}) => {
      setDraft(next);
      unsettled.current = o.settle === false;
      busyUntil.current = Date.now() + holdMs;
      if (enabled) {
        clearTimeout(timer.current);
        timer.current = setTimeout(reconcile, holdMs);
      }
    },
    [holdMs, enabled, reconcile],
  );

  return [draft, edit] as const;
}
