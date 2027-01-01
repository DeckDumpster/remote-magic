# The second round of the mock-up

Asked for by the owner on 2027-01-01, after playing on the live site. It is the real page from `crates/play/page`, changed on this branch, with a stand-in for the server (`fake-connect.js`) and the other players scripted. It is a picture to build from and is never merged as it is: the table's own part (`crates/table`) is not here, and no test was changed.

    python3 -m http.server 8091 --bind 127.0.0.1 --directory mockup/round-2   # then open http://localhost:8091

| File | Holds |
|---|---|
| `index.html` | links to each scene |
| `table.html` | the page, with `fake-connect.js` in place of the connection |
| `cards.js` | the cards it uses, from Scryfall, written by `fetch.mjs` |
| `images/` | what the issues show, taken by `shots.mjs`, which also tries each part once |
