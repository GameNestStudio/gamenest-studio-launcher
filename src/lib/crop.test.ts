import { afterEach, describe, expect, it, vi } from "vitest";
import { EncodeError, coverCrop, encodeImage, pickFormat } from "./crop";

describe("coverCrop", () => {
  it("crops a wide source horizontally, centred", () => {
    expect(coverCrop(4000, 3000, 256, 256)).toEqual({ sx: 500, sy: 0, sw: 3000, sh: 3000 });
  });
  it("crops a tall source vertically, centred", () => {
    expect(coverCrop(1000, 1000, 1200, 400)).toEqual({ sx: 0, sy: 333, sw: 1000, sh: 333 });
  });
  it("keeps a source with the target ratio whole", () => {
    expect(coverCrop(1200, 400, 1200, 400)).toEqual({ sx: 0, sy: 0, sw: 1200, sh: 400 });
  });
});

describe("pickFormat", () => {
  it("maps webp and jpeg, rejects everything else", () => {
    expect(pickFormat("image/webp")).toBe("webp");
    expect(pickFormat("image/jpeg")).toBe("jpeg");
    expect(pickFormat("image/png")).toBeNull();
    expect(pickFormat("")).toBeNull();
  });
});

// Node has no FileReader; a minimal stand-in that yields a data: URL.
class FakeFileReader {
  result: string | null = null;
  onload: (() => void) | null = null;
  onerror: (() => void) | null = null;
  readAsDataURL(blob: Blob) {
    void blob.arrayBuffer().then((buf) => {
      this.result = `data:${blob.type};base64,${btoa(String.fromCharCode(...new Uint8Array(buf)))}`;
      this.onload?.();
    });
  }
}

describe("encodeImage", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  async function codeOf(p: Promise<unknown>) {
    try {
      await p;
    } catch (e) {
      expect(e).toBeInstanceOf(EncodeError);
      return (e as EncodeError).code;
    }
    return null;
  }

  it("rejects files over 5 MB before decoding", async () => {
    const bitmap = vi.fn();
    vi.stubGlobal("createImageBitmap", bitmap);
    const file = new File([new Uint8Array(6 * 1024 * 1024)], "big.png", { type: "image/png" });
    expect(await codeOf(encodeImage(file, "avatar"))).toBe("file_too_large");
    expect(bitmap).not.toHaveBeenCalled();
  });

  it("rejects unsupported and empty types", async () => {
    const gif = new File([new Uint8Array(10)], "a.gif", { type: "image/gif" });
    expect(await codeOf(encodeImage(gif, "avatar"))).toBe("file_unsupported");
    const none = new File([new Uint8Array(10)], "a", { type: "" });
    expect(await codeOf(encodeImage(none, "banner"))).toBe("file_unsupported");
  });

  it("reports an undecodable file as file_unreadable", async () => {
    vi.stubGlobal("createImageBitmap", vi.fn().mockRejectedValue(new Error("bad")));
    const file = new File([new Uint8Array(10)], "a.png", { type: "image/png" });
    expect(await codeOf(encodeImage(file, "avatar"))).toBe("file_unreadable");
  });

  it("falls back to JPEG on a white background and returns plain base64 plus a data URL", async () => {
    const close = vi.fn();
    vi.stubGlobal("createImageBitmap", vi.fn().mockResolvedValue({ width: 400, height: 300, close }));
    const calls: string[] = [];
    const ctx = {
      fillStyle: "",
      globalCompositeOperation: "source-over",
      fillRect: vi.fn((...args: number[]) => calls.push(`fill:${ctx.globalCompositeOperation}:${ctx.fillStyle}:${args.join(",")}`)),
      drawImage: vi.fn(() => calls.push("draw")),
    };
    const requested: string[] = [];
    const canvas = {
      width: 0,
      height: 0,
      getContext: () => ctx,
      toBlob: (cb: (b: Blob | null) => void, type: string) => {
        requested.push(type);
        cb(new Blob(["x"], { type: type === "image/webp" ? "image/png" : "image/jpeg" }));
      },
    };
    vi.stubGlobal("document", { createElement: () => canvas });
    vi.stubGlobal("FileReader", FakeFileReader);

    const file = new File([new Uint8Array(10)], "a.png", { type: "image/png" });
    const result = await encodeImage(file, "avatar");

    expect(result.dataUrl).toBe("data:image/jpeg;base64,eA==");
    expect(result.base64).toBe("eA==");
    expect(requested).toEqual(["image/webp", "image/jpeg"]);
    expect(canvas.width).toBe(256);
    expect(canvas.height).toBe(256);
    expect(ctx.drawImage).toHaveBeenCalledWith(expect.anything(), 50, 0, 300, 300, 0, 0, 256, 256);
    // JPEG has no transparency: white goes behind the picture (destination-over) before the JPEG encode.
    expect(calls).toEqual(["draw", "fill:destination-over:#fff:0,0,256,256"]);
    expect(close).toHaveBeenCalled();
  });

  it("keeps WebP when the browser can encode it", async () => {
    vi.stubGlobal("createImageBitmap", vi.fn().mockResolvedValue({ width: 10, height: 10, close: vi.fn() }));
    const canvas = {
      getContext: () => ({ drawImage: vi.fn(), fillRect: vi.fn() }),
      toBlob: (cb: (b: Blob | null) => void, type: string) => cb(new Blob(["x"], { type })),
    };
    vi.stubGlobal("document", { createElement: () => canvas });
    vi.stubGlobal("FileReader", FakeFileReader);
    const file = new File([new Uint8Array(10)], "a.png", { type: "image/png" });
    const result = await encodeImage(file, "banner");
    expect(result.dataUrl.startsWith("data:image/webp;base64,")).toBe(true);
  });

  it("throws file_unreadable when JPEG also does not come out as JPEG", async () => {
    vi.stubGlobal("createImageBitmap", vi.fn().mockResolvedValue({ width: 10, height: 10, close: vi.fn() }));
    const canvas = {
      getContext: () => ({ drawImage: vi.fn(), fillRect: vi.fn() }),
      toBlob: (cb: (b: Blob | null) => void) => cb(new Blob(["x"], { type: "image/png" })),
    };
    vi.stubGlobal("document", { createElement: () => canvas });
    const file = new File([new Uint8Array(10)], "a.png", { type: "image/png" });
    expect(await codeOf(encodeImage(file, "avatar"))).toBe("file_unreadable");
  });
});
