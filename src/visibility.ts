export function isDocumentHidden(): boolean {
  return typeof document !== "undefined" && document.hidden === true;
}

/**
 * Runs `tick` immediately (when visible) and on a fixed interval only while the
 * document is visible. Clears the timer completely when hidden (e.g. minimized
 * to Windows tray or Android background) and refreshes once on resume.
 */
export function startVisibleInterval(tick: () => void, intervalMs: number): () => void {
  let timer: number | null = null;
  let disposed = false;

  const stopTimer = () => {
    if (timer !== null) {
      window.clearInterval(timer);
      timer = null;
    }
  };

  const startTimer = () => {
    if (disposed || timer !== null || isDocumentHidden()) return;
    tick();
    if (!disposed && !isDocumentHidden()) {
      timer = window.setInterval(() => {
        if (!disposed && !isDocumentHidden()) tick();
      }, intervalMs);
    }
  };

  const onVisibilityChange = () => {
    if (disposed) return;
    if (isDocumentHidden()) stopTimer();
    else startTimer();
  };

  if (typeof document !== "undefined" && typeof document.addEventListener === "function") {
    document.addEventListener("visibilitychange", onVisibilityChange);
  }
  startTimer();

  return () => {
    disposed = true;
    stopTimer();
    if (typeof document !== "undefined" && typeof document.removeEventListener === "function") {
      document.removeEventListener("visibilitychange", onVisibilityChange);
    }
  };
}
