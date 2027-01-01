// Joins the connection to the drawing.
import { connect, seat } from "./connect.js";
import "./features.js";
import "./lists.js";
import { draw } from "./table.js";

const line = document.querySelector("#line");
const say = (text) => {
  line.textContent = text;
  line.hidden = !text;
};

let view = null;
const show = (next) => {
  view = next;
  say("");
  draw(view);
};
addEventListener("resize", () => view && draw(view));

const { join, secret } = seat();
if (secret) connect(join, secret, { show, say });
else say("This browser has no seat at this table.");
