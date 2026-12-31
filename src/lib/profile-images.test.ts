import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("./api", () => ({ getProfileImage: vi.fn() }));

import { getProfileImage } from "./api";
import { profileImages } from "./profile-images.svelte";

const mocked = vi.mocked(getProfileImage);
const tick = () => new Promise((resolve) => setTimeout(resolve, 0));

describe("profileImages.url", () => {
  beforeEach(() => {
    mocked.mockReset();
  });

  it("returns null without a version and never calls the API", () => {
    expect(profileImages.url("u-none", "avatar", null)).toBeNull();
    expect(mocked).not.toHaveBeenCalled();
  });

  it("loads once for concurrent requests of the same key, then serves the data URL", async () => {
    mocked.mockResolvedValue({ dataUrl: "data:image/png;base64,AAA", version: 1 });
    expect(profileImages.url("u-one", "avatar", 1)).toBeNull();
    expect(profileImages.url("u-one", "avatar", 1)).toBeNull();
    expect(mocked).toHaveBeenCalledTimes(1);
    await tick();
    expect(profileImages.url("u-one", "avatar", 1)).toBe("data:image/png;base64,AAA");
    expect(mocked).toHaveBeenCalledTimes(1);
  });

  it("remembers a real 'no picture' answer until the version changes", async () => {
    mocked.mockResolvedValue(null);
    profileImages.url("u-none-pic", "avatar", 1);
    await tick();
    expect(profileImages.url("u-none-pic", "avatar", 1)).toBeNull();
    expect(profileImages.url("u-none-pic", "avatar", 1)).toBeNull();
    expect(mocked).toHaveBeenCalledTimes(1);
  });

  describe("a failed load", () => {
    beforeEach(() => vi.useFakeTimers());
    afterEach(() => vi.useRealTimers());

    it("returns null, is not retried within 60 s, and loads again after that", async () => {
      mocked.mockRejectedValueOnce(new Error("boom"));
      expect(profileImages.url("u-fail", "banner", 1)).toBeNull();
      await vi.advanceTimersByTimeAsync(0);
      expect(mocked).toHaveBeenCalledTimes(1);

      await vi.advanceTimersByTimeAsync(59_000);
      expect(profileImages.url("u-fail", "banner", 1)).toBeNull();
      expect(mocked).toHaveBeenCalledTimes(1);

      mocked.mockResolvedValue({ dataUrl: "data:image/png;base64,BBB", version: 1 });
      await vi.advanceTimersByTimeAsync(1_000);
      expect(profileImages.url("u-fail", "banner", 1)).toBeNull();
      expect(mocked).toHaveBeenCalledTimes(2);
      await vi.advanceTimersByTimeAsync(0);
      expect(profileImages.url("u-fail", "banner", 1)).toBe("data:image/png;base64,BBB");
    });
  });
});
