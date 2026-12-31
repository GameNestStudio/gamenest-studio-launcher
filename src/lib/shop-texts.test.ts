import { describe, expect, it } from "vitest";
import { shopTexts } from "./shop-texts";

describe("shopTexts", () => {
  it("counts one and many in both sections", () => {
    expect(shopTexts.game.count(1)).toBe("1 Spiel");
    expect(shopTexts.game.count(2)).toBe("2 Spiele");
    expect(shopTexts.software.count(0)).toBe("0 Programme");
    expect(shopTexts.software.count(1)).toBe("1 Programm");
    expect(shopTexts.software.count(2)).toBe("2 Programme");
  });
});
