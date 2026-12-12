const reduce = () => matchMedia("(prefers-reduced-motion: reduce)").matches;

export function setCount(el, n) {
  const shown = n > 99 ? "99+" : String(n);
  const cur = el.querySelector("span:not([data-leave])");
  const wasEmpty = el.hasAttribute("data-empty");
  el.toggleAttribute("data-empty", n === 0);
  el.dataset.n = String(n);
  if (n === 0 || (cur && cur.textContent === shown)) return;
  if (wasEmpty) { el.innerHTML = `<span>${shown}</span>`; return; }
  const next = document.createElement("span");
  next.textContent = shown;
  next.setAttribute("data-enter", "");
  el.append(next);
  void next.offsetWidth;
  next.removeAttribute("data-enter");
  if (cur) {
    cur.setAttribute("data-leave", "");
    setTimeout(() => cur.remove(), 280);
  }
}

export function popTag(t, delay) {
  if (!delay || reduce()) return;
  return t.animate([{ transform: "scale(0.6)", opacity: 0 }, { transform: "scale(1)", opacity: 1 }], { duration: 320, easing: "cubic-bezier(0.3, 1.5, 0.5, 1)", fill: "backwards", delay });
}

export function removeTag(t) {
  const next =  (t.nextElementSibling?.querySelector("button") || t.previousElementSibling?.querySelector("button") || null);
  const hadFocus = !!document.activeElement && t.contains(document.activeElement);
  if (reduce()) { if (hadFocus) next?.focus(); return Promise.resolve(); }
  const w = t.offsetWidth;
  t.style.pointerEvents = "none";

  const done = t.animate([
    { width: w + "px", marginRight: "0px", opacity: 1, transform: "scale(1)" },
    { width: "0px", marginRight: "-6px", paddingLeft: "0px", paddingRight: "0px", opacity: 0, transform: "scale(0.85)" },
  ], { duration: 240, easing: "cubic-bezier(0.4, 0, 0.2, 1)", fill: "forwards" }).finished.then(() => {});
  if (hadFocus) next?.focus();
  return done;
}
