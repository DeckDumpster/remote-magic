// Joins the connection to the drawing.
import { begin, connect } from "./connect.js";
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

// A phone held sideways is too short for the table, and narrower than it: there the table is laid out on a page this
// wide, drawn smaller to fit.
const PHONE = 600, TALL = 520;
const fit = () => {
  const [short, long] = [screen.width, screen.height].sort((a, b) => a - b);
  if (short < PHONE) document.querySelector("meta[name=viewport]").content = `width=${Math.max(1000, Math.round((TALL * long) / short))}`;
};

const show = (view, news) => {
  if (!ui.view) fit();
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

const join = location.pathname.match(/^\/table\/([^/]+)/)?.[1];
// The table is not this page's any more: one line, and the way to another.
const gone = (text) => {
  say("");
  lobby.gone(text);
};
const sit = () => {
  const waiting = (message) => lobby.waiting(message, join, begin);
  connect(join, { show, say, gone, away, ended, hint, pointed, renamed: rename, lobby: waiting, shown: (info) => shown.forEach((f) => f(info)) });
};
if (!join) lobby.start();
else lobby.arrive(join, sit, say, gone);
