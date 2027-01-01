// Looks up the cards this mock-up uses on Scryfall once and writes cards.js.
// Usage: node fetch.mjs
import { writeFile } from "node:fs/promises";

const MINE = `1 Freya Crescent 138
1 Rosa, Resolute White Mage 555
1 Cloud, Planet's Champion 552
1 Adelbert Steiner 422
1 Dragoon's Lance 17
1 Machinist's Arsenal 23
1 Samurai's Katana 154
1 White Mage's Staff 42
1 White Auracite 41
1 Fate of the Sun-Cryst 19
1 Mountain 303
1 Mountain 304
1 Plains 294
1 Plains 295
1 Plains 296
1 Swamp 300
1 Swamp 301`;
const identifiers = MINE.split("\n").map((l) => ({ set: "fin", collector_number: l.match(/\d+$/)[0] }));
const res = await fetch("https://api.scryfall.com/cards/collection", {
  method: "POST",
  headers: { "Content-Type": "application/json", "User-Agent": "mtg-art-fetch/1.0", Accept: "application/json" },
  body: JSON.stringify({ identifiers }),
});
if (!res.ok) throw new Error(`Scryfall answered ${res.status}`);
const { data, not_found } = await res.json();
const cards = Object.fromEntries(data.map((c) => {
  const [, right = ""] = [null, c.type_line];
  const f = c.card_faces?.[0] ?? c, pics = c.image_uris ?? f.image_uris;
  return [`${c.name} ${c.collector_number}`, {
    name: c.name,
    types: right.replace("—", " ").split(/\s+/).filter(Boolean),
    mana_cost: c.mana_cost ?? f.mana_cost ?? "", colors: c.colors ?? f.colors ?? [], abilities: c.keywords ?? [],
    power: c.power ?? f.power ?? null, toughness: c.toughness ?? f.toughness ?? null,
    makes: /Land/.test(c.type_line) ? (c.produced_mana ?? []) : [], image: pics.normal, art: pics.art_crop,
  }];
}));
await writeFile(new URL("cards.js", import.meta.url), `// Written by fetch.mjs.\nexport const CARDS = ${JSON.stringify(cards, null, 1)};\n`);
console.log(Object.keys(cards).join(", "), "| not found:", JSON.stringify(not_found));
