// What the two areas of the shop call their things.
import type { Kind } from "./types";

interface ShopTexts {
  tab: string;
  all: string;
  count: (n: number) => string;
  more: string;
  missing: string;
  owned: string;
}

export const shopTexts: Record<Kind, ShopTexts> = {
  game: {
    tab: "Spiele",
    all: "Alle Spiele",
    count: (n) => (n === 1 ? "1 Spiel" : `${n} Spiele`),
    more: "Mehr Spiele sind in Arbeit",
    missing: "Dieses Spiel gibt es nicht mehr im Shop.",
    owned: "In der Bibliothek",
  },
  software: {
    tab: "Software",
    all: "Alle Software",
    count: (n) => (n === 1 ? "1 Programm" : `${n} Programme`),
    more: "Mehr Software ist in Arbeit",
    missing: "Dieses Programm gibt es nicht mehr im Shop.",
    owned: "Installiert",
  },
};
