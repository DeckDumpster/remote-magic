// The seat this browser holds, and the view the server keeps up to date for it.

// The address's # part holds the secret, and the browser remembers it for the table.
export function seat() {
  const join = location.pathname.match(/^\/table\/([^/]+)/)?.[1];
  if (!join) return {};
  const key = `secret:${join}`;
  if (location.hash.length > 1) localStorage.setItem(key, location.hash.slice(1));
  return { join, secret: localStorage.getItem(key) };
}

// Puts what an update says has changed into a view.
function apply(view, delta) {
  if (delta.moment) view.moment = delta.moment;
  Object.assign(view.players, delta.players);
  for (const id of delta.gone ?? []) delete view.objects[id];
  Object.assign(view.objects, delta.objects);
  if (delta.unseen) view.unseen = delta.unseen;
  for (const [name, fact] of Object.entries(delta.facts ?? {})) {
    if (fact) view.facts[name] = fact;
    else delete view.facts[name];
  }
}

export function connect(join, secret, { show, say }) {
  const scheme = location.protocol === "https:" ? "wss" : "ws";
  const socket = new WebSocket(`${scheme}://${location.host}/api/tables/${join}/ws?secret=${encodeURIComponent(secret)}`);
  let view = null, heard = false;
  socket.onmessage = ({ data }) => {
    const message = JSON.parse(data);
    heard = true;
    if (message.type === "lobby") say("The game has not begun yet.");
    else if (message.type === "snapshot") show((view = message.view));
    else if (message.type === "update") {
      apply(view, message.delta);
      show(view);
    } else if (message.type === "reply" && message.view) show((view = message.view));
  };
  socket.onclose = () => {
    if (!heard) say("This table can't be opened from here.");
  };
}
