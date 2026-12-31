import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("./api", () => ({ getItemIcon: vi.fn() }));

import { getItemIcon } from "./api";
import { itemIcons, toDataUrl } from "./item-icons.svelte";

const mocked = vi.mocked(getItemIcon);
const tick = () => new Promise((resolve) => setTimeout(resolve, 0));

/** The eight bytes every PNG starts with, and what they are as a data: URL. */
const PNG = [137, 80, 78, 71, 13, 10, 26, 10];
const DATA_URL = "data:image/png;base64,iVBORw0KGgo=";
const ADDRESS = "https://a.test/i.png";

describe("toDataUrl", () => {
  it("turns the bytes into a PNG data URL, whichever way they arrive", () => {
    expect(toDataUrl(new Uint8Array(PNG).buffer)).toBe(DATA_URL);
    expect(toDataUrl(PNG)).toBe(DATA_URL);
  });

  it("copes with a picture larger than one call's worth of arguments", () => {
    const large = toDataUrl(new Uint8Array(200_000).buffer);
    expect(large.length).toBe("data:image/png;base64,".length + Math.ceil(200_000 / 3) * 4);
  });
});

describe("itemIcons.of", () => {
  beforeEach(() => {
    mocked.mockReset();
  });

  it("is 'none' for an entry without a logo and never calls the API", () => {
    expect(itemIcons.of({ id: "ohne" })).toEqual({ status: "none" });
    expect(itemIcons.of({ id: "ohne", icon: null })).toEqual({ status: "none" });
    expect(mocked).not.toHaveBeenCalled();
  });

  it("loads once for concurrent requests, then serves the picture", async () => {
    mocked.mockResolvedValue(new Uint8Array(PNG).buffer);
    const item = { id: "einmal", icon: ADDRESS };
    expect(itemIcons.of(item)).toEqual({ status: "loading" });
    expect(itemIcons.of(item)).toEqual({ status: "loading" });
    expect(mocked).toHaveBeenCalledTimes(1);
    expect(mocked).toHaveBeenCalledWith("einmal");
    await tick();
    expect(itemIcons.of(item)).toEqual({ status: "ready", dataUrl: DATA_URL });
    expect(mocked).toHaveBeenCalledTimes(1);
  });

  it("loads again when the list names a new address, and keeps the old picture", async () => {
    mocked.mockResolvedValue(PNG);
    itemIcons.of({ id: "neu", icon: ADDRESS });
    await tick();
    expect(itemIcons.of({ id: "neu", icon: `${ADDRESS}?2` })).toEqual({ status: "loading" });
    expect(mocked).toHaveBeenCalledTimes(2);
    expect(itemIcons.of({ id: "neu", icon: ADDRESS })).toEqual({ status: "ready", dataUrl: DATA_URL });
  });

  describe("a failed load", () => {
    beforeEach(() => vi.useFakeTimers());
    afterEach(() => vi.useRealTimers());

    it("is 'none', is not retried within 60 s, and loads again after that", async () => {
      const item = { id: "kaputt", icon: ADDRESS };
      mocked.mockRejectedValueOnce(new Error("boom"));
      expect(itemIcons.of(item)).toEqual({ status: "loading" });
      await vi.advanceTimersByTimeAsync(0);
      expect(itemIcons.of(item)).toEqual({ status: "none" });
      expect(mocked).toHaveBeenCalledTimes(1);

      await vi.advanceTimersByTimeAsync(59_000);
      expect(itemIcons.of(item)).toEqual({ status: "none" });
      expect(mocked).toHaveBeenCalledTimes(1);

      mocked.mockResolvedValue(PNG);
      await vi.advanceTimersByTimeAsync(1_000);
      // The pattern stays while the second try runs: no flicker to an empty tile.
      expect(itemIcons.of(item)).toEqual({ status: "none" });
      expect(mocked).toHaveBeenCalledTimes(2);
      await vi.advanceTimersByTimeAsync(0);
      expect(itemIcons.of(item)).toEqual({ status: "ready", dataUrl: DATA_URL });
    });
  });
});
