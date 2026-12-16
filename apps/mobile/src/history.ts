// WebView history traversals are asynchronous. Page navigation and a picker
// being unmounted must share the same traversal instead of both calling back().
export const HISTORY_RETURN_TIMEOUT_MS = 1000;
let returning: Promise<void> | undefined;

declare global {
  interface Window {
    orchesterHandleBack?: () => boolean;
  }
}

export function isHistoryReturning() {
  return returning !== undefined;
}

export function returnThroughHistory(): Promise<void> {
  if (returning) return returning;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const traversal = new Promise<void>((resolve) => {
    const finish = () => {
      if (timer !== undefined) clearTimeout(timer);
      timer = undefined;
      window.removeEventListener("popstate", finish);
      returning = undefined;
      resolve();
    };
    window.addEventListener("popstate", finish);
    // A reloaded WebView can restore stale history state with no entry to
    // traverse to. Never leave every later Back gesture blocked forever.
    timer = setTimeout(finish, HISTORY_RETURN_TIMEOUT_MS);
  });
  returning = traversal;
  window.history.back();
  return traversal;
}
