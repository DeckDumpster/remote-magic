// Joins the connection to the drawing.
import { begin, connect, seat } from "./connect.js";
import "./features.js";
import { pointed } from "./features/combat.js";
import { shown } from "./lists.js";
import { hint } from "./hint.js";
import * as lobby from "./lobby.js";
import { draw, redraw, rename, ui } from "./table.js";

const line = document.querySelector("#line");
const say = (text) => {
  line.textContent = text;
  line.hidden = !text;
};

const show = (view, news) => {
  lobby.close();
  draw(view, news);
};
addEventListener("resize", redraw);

const away = (seats) => {
  ui.away = new Set(seats);
  redraw();
};
// Nothing more can be done, so nothing drawn from here on offers it.
const ended = () => {
  ui.over = true;
  document.querySelector("#pop").hidden = true;
  document.querySelector("#dlg").close();
  redraw();
};

const { join, secret } = seat();
const sit = (secret) => {
  const waiting = (message) => lobby.waiting(message, join, secret, begin);
  connect(join, secret, { show, say, away, ended, hint, pointed, renamed: rename, lobby: waiting, shown: (info) => shown.forEach((f) => f(info)) });
};
if (!join) lobby.start();
else if (secret) sit(secret);
else lobby.arrive(join, sit, say);
