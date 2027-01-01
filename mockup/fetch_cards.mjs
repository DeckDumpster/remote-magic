// Looks up the mock-up's cards on Scryfall once and writes cards.json.
// Usage: node fetch_cards.mjs DECK_LIST_TXT
import { readFile, writeFile } from "node:fs/promises";

const mine = (await readFile(process.argv[2], "utf8")).split("\n").map((l) => l.trim()).filter((l) => l && !l.startsWith("#"));
const decks = [
  { name: "Vihaan", commander: "Vihaan, Goldwaker", cards: mine },
  { name: "Cloud", commander: "Cloud, Ex-SOLDIER", cards: ["Command Tower", "Sacred Foundry", "Stomping Ground", "Temple Garden", "Clifftop Retreat", "Forest", "Plains", "Mountain", "Sol Ring", "Buster Sword", "Lightning Greaves", "Swiftfoot Boots", "Puresteel Paladin", "Bronze Guardian", "Sun Titan", "Cultivate", "Swords to Plowshares", "Champion's Helm", "Danitha Capashen, Paragon", "Tifa Lockhart"] },
  { name: "Sauron", commander: "Sauron, Lord of the Rings", cards: ["Command Tower", "Watery Grave", "Blood Crypt", "Steam Vents", "Island", "Swamp", "Mountain", "Sol Ring", "Arcane Signet", "Orcish Bowmasters", "Gollum, Patient Plotter", "Notion Thief", "Troll of Khazad-dûm", "Counterspell", "Toxic Deluge", "Nazgûl", "Siege-Gang Commander", "Feed the Swarm", "Treasure Cruise"] },
  { name: "Vito", commander: "Vito, Thorn of the Dusk Rose", cards: ["Castle Locthwain", "Swamp", "Bojuka Bog", "Cabal Coffers", "Sol Ring", "Mind Stone", "Vampire Nighthawk", "Gifted Aetherborn", "Captivating Vampire", "Gray Merchant of Asphodel", "Exsanguinate", "Sheoldred, the Apocalypse", "Syr Konrad, the Grim", "Bloodghast", "Sign in Blood", "Murder"] },
];

async function collection(identifiers) {
  const found = [], missing = [];
  for (let i = 0; i < identifiers.length; i += 75) {
    const res = await fetch("https://api.scryfall.com/cards/collection", {
      method: "POST",
      headers: { "Content-Type": "application/json", "User-Agent": "mtg-art-fetch/1.0", Accept: "application/json" },
      body: JSON.stringify({ identifiers: identifiers.slice(i, i + 75) }),
    });
    if (!res.ok) throw new Error(`Scryfall answered ${res.status}`);
    const page = await res.json();
    found.push(...page.data);
    missing.push(...page.not_found);
    await new Promise((r) => setTimeout(r, 150));
  }
  return { found, missing };
}

const slim = (c) => {
  const f = c.card_faces ?? [c], pics = c.image_uris ? [c.image_uris] : f.map((x) => x.image_uris);
  return {
    name: c.name, type: c.type_line ?? f[0].type_line, cost: c.mana_cost ?? f[0].mana_cost ?? "", text: c.oracle_text ?? f.map((x) => x.oracle_text).join("\n//\n"),
    pt: (c.power ?? f[0].power) === undefined ? null : [c.power ?? f[0].power, c.toughness ?? f[0].toughness],
    keywords: c.keywords ?? [], image: pics[0].normal, back: pics[1]?.normal ?? null,
    art: pics[0].art_crop, backArt: pics[1]?.art_crop ?? null, colors: c.colors ?? f[0].colors ?? [], makes: c.produced_mana ?? [],
  };
};

const names = [...new Set(decks.flatMap((d) => [d.commander, ...d.cards]))];
const { found, missing } = await collection(names.map((n) => ({ name: n.split(" // ")[0] })));
const cards = Object.fromEntries(found.map((c) => [c.name, slim(c)]));
// A list may name only the front face.
const full = (n) => (cards[n] ? n : Object.keys(cards).find((k) => k.split(" // ")[0] === n.split(" // ")[0]));
const makes = (d) => {
  const inDeck = new Set([d.commander, ...d.cards].map(full));
  const made = new Map(found.filter((c) => inDeck.has(c.name)).flatMap((c) => c.all_parts ?? []).filter((p) => p.component === "token").map((p) => [p.name + p.type_line, p.id]));
  return [...made.values()];
};
const ids = decks.map(makes);
const tokenCards = (await collection([...new Set(ids.flat())].map((id) => ({ id })))).found;
const tokens = Object.fromEntries(tokenCards.map((c) => [c.id, slim(c)]));

await writeFile(new URL("cards.json", import.meta.url), JSON.stringify({
  cards, tokens,
  decks: decks.map((d, i) => ({ name: d.name, commander: full(d.commander), cards: d.cards.map(full).filter(Boolean), tokens: ids[i] })),
}));
console.log(`${found.length} cards, ${tokenCards.length} tokens; not found: ${missing.map((m) => m.name ?? m.id).join(", ") || "none"}`);
