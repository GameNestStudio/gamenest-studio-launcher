import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Component } from "svelte";
import { render } from "svelte/server";
import type { Game } from "../lib/types";

vi.mock("../lib/api", () => ({ getItemIcon: vi.fn() }));

import { getItemIcon } from "../lib/api";
import Cover from "./Cover.svelte";

const mocked = vi.mocked(getItemIcon);
const tick = () => new Promise((resolve) => setTimeout(resolve, 0));
const PNG = [137, 80, 78, 71, 13, 10, 26, 10];

function game(id: string, icon?: string): Game {
  return {
    id,
    kind: "software",
    name: id,
    tagline: "",
    description: "",
    status: "available",
    version: "v1",
    sizeBytes: 1,
    tags: [],
    palette: ["#d81f2f", "#ff918b"],
    achievements: [],
    releaseNotes: [],
    icon,
  };
}

const html = (item: Game, wide?: boolean) =>
  render(Cover as Component<{ game: Game; wide?: boolean }>, { props: { game: item, wide } }).body;

describe("Cover", () => {
  beforeEach(() => {
    mocked.mockReset();
  });

  it("draws the pattern for an entry without a logo", () => {
    const body = html(game("ohne-logo"));
    expect(body).toContain("<polygon");
    expect(body).not.toContain("<img");
    expect(mocked).not.toHaveBeenCalled();
  });

  it("shows a dark tile without pattern while the logo loads", () => {
    mocked.mockReturnValue(new Promise(() => {}));
    const body = html(game("laedt", "https://a.test/i.png"));
    expect(body).toContain('class="logo');
    expect(body).not.toContain("<polygon");
    expect(body).not.toContain("<img");
  });

  it("marks the tile of a banner, where the logo sits at the side", () => {
    mocked.mockReturnValue(new Promise(() => {}));
    const classes = (body: string) => /class="(logo[^"]*)"/.exec(body)![1]!.split(" ");
    expect(classes(html(game("banner", "https://a.test/i.png"), true))).toContain("wide");
    expect(classes(html(game("kachel", "https://a.test/i.png")))).not.toContain("wide");
  });

  it("shows only the logo once it is there", async () => {
    mocked.mockResolvedValue(PNG);
    const item = game("da", "https://a.test/i.png");
    html(item);
    await tick();
    const body = html(item);
    expect(body).toContain('<img src="data:image/png;base64,iVBORw0KGgo="');
    expect(body).not.toContain("<polygon");
  });

  it("falls back to the pattern when the logo cannot be loaded", async () => {
    mocked.mockRejectedValue(new Error("offline"));
    const item = game("offline", "https://a.test/i.png");
    html(item);
    await tick();
    const body = html(item);
    expect(body).toContain("<polygon");
    expect(body).not.toContain("<img");
  });
});
