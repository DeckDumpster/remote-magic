// Redrawing only what changed: everything else stays the same element.

export const paint = (e, html) => {
  if (e.painted !== html) {
    e.painted = html;
    e.innerHTML = html;
  }
};

export const dress = (e, cls, css) => {
  const look = `${cls}|${css}`;
  if (e.look !== look) {
    e.look = look;
    e.className = cls;
    e.style.cssText = css;
  }
};

const mold = document.createElement("template");
// Makes `e` hold one element for each [key, html], keeping those whose html is unchanged.
export function lay(e, list) {
  const old = e.tiles ?? new Map();
  const now = new Map(
    list.map(([key, html]) => {
      let child = old.get(key);
      if (child?.painted !== html) {
        mold.innerHTML = html;
        child = mold.content.firstElementChild;
        child.painted = html;
      }
      return [key, child];
    }),
  );
  old.forEach((child, key) => {
    if (now.get(key) !== child) child.remove();
  });
  let n = 0;
  now.forEach((child) => {
    if (e.children[n] !== child) e.insertBefore(child, e.children[n] ?? null);
    n++;
  });
  e.tiles = now;
}
