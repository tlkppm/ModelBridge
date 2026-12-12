export class GooSlide {
  static LEAD = { w: 34, z: 0.86 };
  static TRAIL = { w: 19, z: 0.78 };
  static SQUASH = 0.12;

  constructor(el, { axis = "x", keepCross = false } = {}) {
    Object.assign(this, { el, axis, keepCross });
    this.reduce = matchMedia("(prefers-reduced-motion: reduce)");
    this.a = { x: 0, v: 0 };
    this.b = { x: 0, v: 0 };
    this.tick = this.tick.bind(this);
  }

  to(target, instant = false) {
    const x = this.axis === "x";
    const start = x ? target.offsetLeft : target.offsetTop;
    const size = x ? target.offsetWidth : target.offsetHeight;
    this.cross = x ? target.offsetTop : target.offsetLeft;
    this.crossSize = x ? target.offsetHeight : target.offsetWidth;
    this.ta = start;
    this.tb = start + size;
    this.size = size;

    const sq = parseFloat(getComputedStyle(this.el).getPropertyValue("--fabric-slide-squash"));
    this.squash = Number.isFinite(sq) ? sq : GooSlide.SQUASH;
    if (instant || this.reduce.matches || !this.placed) {
      this.a = { x: this.ta, v: 0 };
      this.b = { x: this.tb, v: 0 };
      this.placed = true;
      cancelAnimationFrame(this.raf); this.raf = 0;
      this.#paint();
      return;
    }

    this.forward = this.ta > this.a.x;
    if (!this.raf) { this.last = performance.now(); this.raf = requestAnimationFrame(this.tick); }
  }

  tick(now) {
    const dt = Math.min(1 / 30, Math.max(0, (now - this.last) / 1000));
    this.last = now;
    const { LEAD, TRAIL } = GooSlide;
    const ka = this.forward ? TRAIL : LEAD, kb = this.forward ? LEAD : TRAIL;
    GooSlide.#spring(this.a, this.ta, ka.w, ka.z, dt);
    GooSlide.#spring(this.b, this.tb, kb.w, kb.z, dt);
    this.#paint();
    const still = Math.abs(this.a.x - this.ta) < 0.05 && Math.abs(this.b.x - this.tb) < 0.05 &&
      Math.abs(this.a.v) < 0.5 && Math.abs(this.b.v) < 0.5;
    if (still) { this.a = { x: this.ta, v: 0 }; this.b = { x: this.tb, v: 0 }; this.#paint(); this.raf = 0; return; }
    this.raf = requestAnimationFrame(this.tick);
  }

  #paint() {
    const x = this.axis === "x";
    const len = Math.max(1, this.b.x - this.a.x);

    const stretch = Math.max(0, len / this.size - 1);
    const k = this.squash ?? GooSlide.SQUASH;
    const squash = 1 - Math.min(k, stretch * k * 1.6);
    const s = this.el.style;
    if (x) {
      s.width = len.toFixed(2) + "px";
      if (!this.keepCross) s.height = this.crossSize + "px";
      s.transform = `translate(${this.a.x.toFixed(2)}px, ${this.keepCross ? 0 : this.cross}px) scaleY(${squash.toFixed(4)})`;
    } else {
      s.height = len.toFixed(2) + "px";
      if (!this.keepCross) s.width = this.crossSize + "px";
      s.transform = `translate(${this.keepCross ? 0 : this.cross}px, ${this.a.x.toFixed(2)}px) scaleX(${squash.toFixed(4)})`;
    }
  }

  static #spring(s, target, w, z, dt) {
    const n = Math.ceil(dt / 0.004), h = dt / n;
    for (let i = 0; i < n; i++) {
      s.v += (-w * w * (s.x - target) - 2 * z * w * s.v) * h;
      s.x += s.v * h;
    }
  }
}
