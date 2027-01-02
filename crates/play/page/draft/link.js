// The link that hands a draft's finished decks to deckdumpster (docs/drafting.md, "The draft, to
// deckdumpster"). All of the draft is after the `#`, which a browser sends to no server.

// deckdumpster refuses a longer name.
const NAME = 60;

// `made` is in seconds since 1970. A player of a pack draft has `packs`, and of a card draft
// `main`, `side` and `basics`.
export function link(deckdumpster, { draft, cube, kind, made, players }) {
  const handed = {
    v: 1, draft, cube, kind, made: new Date(made * 1000).toISOString().slice(0, 10),
    players: players.map(({ seat, name, packs = [], main = [], side = [], basics = {} }) =>
      ({ seat, name: [...name].slice(0, NAME).join(""), packs, main, side, basics })),
  };
  const bytes = new TextEncoder().encode(JSON.stringify(handed));
  const base64 = btoa(Array.from(bytes, (byte) => String.fromCharCode(byte)).join(""));
  return `${deckdumpster}/draft#${base64.replaceAll("+", "-").replaceAll("/", "_").replaceAll("=", "")}`;
}
