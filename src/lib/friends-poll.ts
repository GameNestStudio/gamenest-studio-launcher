// A timer that calls `run` right away and then every `everyMs`, until stopped.
// Starting twice keeps the single timer; a rejected `run` never stops the polling.
export interface Poller {
  start(): void;
  stop(): void;
  readonly running: boolean;
}

export function createPoller(run: () => Promise<void>, everyMs: number): Poller {
  let timer: ReturnType<typeof setInterval> | null = null;

  const tick = () => {
    void run().catch(() => {});
  };

  return {
    start() {
      if (timer !== null) return;
      timer = setInterval(tick, everyMs);
      tick();
    },
    stop() {
      if (timer === null) return;
      clearInterval(timer);
      timer = null;
    },
    get running() {
      return timer !== null;
    },
  };
}
