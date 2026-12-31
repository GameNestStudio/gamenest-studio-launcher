import { describe, expect, it } from "vitest";
import { isOwnProfile, relationAfter } from "./profile-logic";

describe("relationAfter", () => {
  it("follows the server for a request", () => {
    expect(relationAfter("request", "outgoing")).toBe("outgoing");
    expect(relationAfter("request", "friend")).toBe("friend");
    expect(relationAfter("request", null)).toBe("outgoing");
  });

  it("maps the other actions", () => {
    expect(relationAfter("accept", null)).toBe("friend");
    for (const action of ["decline", "cancel", "remove"] as const) {
      expect(relationAfter(action, null)).toBe("none");
    }
  });
});

describe("isOwnProfile", () => {
  it("treats no name as own", () => {
    expect(isOwnProfile(undefined, "Leo")).toBe(true);
  });

  it("ignores case", () => {
    expect(isOwnProfile("leo", "Leo")).toBe(true);
    expect(isOwnProfile("Mia", "Leo")).toBe(false);
  });

  it("is not own when signed out with a name", () => {
    expect(isOwnProfile("Mia", null)).toBe(false);
  });
});
