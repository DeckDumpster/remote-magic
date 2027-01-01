// Joins the connection to the drawing.
import { connect, seat } from "./connect.js";
import "./features.js";
import "./lists.js";
import { draw, redraw } from "./table.js";

const line = document.querySelector("#line");
const say = (text) => {
  line.textContent = text;
  line.hidden = !text;
};

const show = (view) => {
  say("");
  draw(view);
};
addEventListener("resize", redraw);

const { join, secret } = seat();
if (secret) connect(join, secret, { show, say });
else say("This browser has no seat at this table.");
