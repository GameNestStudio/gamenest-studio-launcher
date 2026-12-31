import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createPoller } from "./friends-poll";

describe("createPoller", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("runs once right away on start", () => {
    const run = vi.fn(async () => {});
    const poller = createPoller(run, 120_000);
    poller.start();
    expect(run).toHaveBeenCalledTimes(1);
    expect(poller.running).toBe(true);
    poller.stop();
  });

  it("runs again after every interval", () => {
    const run = vi.fn(async () => {});
    const poller = createPoller(run, 120_000);
    poller.start();
    vi.advanceTimersByTime(120_000);
    expect(run).toHaveBeenCalledTimes(2);
    vi.advanceTimersByTime(120_000);
    expect(run).toHaveBeenCalledTimes(3);
    poller.stop();
  });

  it("a second start does not add a second timer", () => {
    const run = vi.fn(async () => {});
    const poller = createPoller(run, 120_000);
    poller.start();
    poller.start();
    expect(run).toHaveBeenCalledTimes(1);
    vi.advanceTimersByTime(120_000);
    expect(run).toHaveBeenCalledTimes(2);
    poller.stop();
  });

  it("stop ends the timer", () => {
    const run = vi.fn(async () => {});
    const poller = createPoller(run, 120_000);
    poller.start();
    poller.stop();
    expect(poller.running).toBe(false);
    vi.advanceTimersByTime(240_000);
    expect(run).toHaveBeenCalledTimes(1);
  });

  it("can start again after stop", () => {
    const run = vi.fn(async () => {});
    const poller = createPoller(run, 120_000);
    poller.start();
    poller.stop();
    poller.start();
    expect(run).toHaveBeenCalledTimes(2);
    poller.stop();
  });
});
