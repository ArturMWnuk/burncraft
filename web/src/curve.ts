// Edytor krzywej (REQ-06-022, REQ-06-023): klik dodaje punkt, przeciągnięcie go przesuwa,
// podwójny klik usuwa. Z klawiatury: strzałki, Tab w polu wybiera okno, Delete usuwa.

export type Point = [number, number];

const NS = "http://www.w3.org/2000/svg";
const MAX_POINTS = 32;
/** Zasięg chwytania punktu, px ekranu. */
const GRAB = 12;

function svg(tag: string, attrs: Record<string, string | number>, ...children: Node[]): SVGElement {
  const e = document.createElementNS(NS, tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, String(v));
  e.append(...children);
  return e;
}

/** Ta sama interpolacja co w rdzeniu (bc-image/curve.rs): Fritsch i Carlson 1980. */
export function curveAt(p: Point[], x: number): number {
  const last = p.length - 1;
  if (x <= p[0][0]) return p[0][1];
  if (x >= p[last][0]) return p[last][1];
  const d = p.slice(1).map((q, i) => (q[1] - p[i][1]) / (q[0] - p[i][0]));
  const m = p.map((_, i) => (i === 0 ? d[0] : i === last ? d[last - 1] : d[i - 1] * d[i] <= 0 ? 0 : (d[i - 1] + d[i]) / 2));
  d.forEach((s, i) => {
    if (s === 0) {
      m[i] = m[i + 1] = 0;
      return;
    }
    const [a, b] = [m[i] / s, m[i + 1] / s];
    const r = Math.hypot(a, b);
    if (r > 3) [m[i], m[i + 1]] = [((3 * a) / r) * s, ((3 * b) / r) * s];
  });
  const i = p.findIndex((q) => q[0] > x) - 1;
  const w = p[i + 1][0] - p[i][0];
  const t = (x - p[i][0]) / w;
  const [t2, t3] = [t * t, t * t * t];
  return (2 * t3 - 3 * t2 + 1) * p[i][1] + (t3 - 2 * t2 + t) * w * m[i] + (3 * t2 - 2 * t3) * p[i + 1][1] + (t3 - t2) * w * m[i + 1];
}

export interface CurveHost {
  /** Zmiana w trakcie przeciągania. */
  input(p: Point[]): void;
  /** Zatwierdzona krzywa. */
  change(p: Point[]): void;
}

export class CurveEditor {
  readonly el: SVGSVGElement;
  private p: Point[];
  private at = -1;
  private drag: { moved: boolean } | null = null;
  private disabled = false;

  /** `max`: koniec obu osi. */
  constructor(private max: number, id: string, command: string, private host: CurveHost) {
    this.p = this.straight();
    this.el = svg("svg", { viewBox: "0 0 255 255", class: "curve", tabindex: 0, role: "application", "data-testid": id, "data-command": command }) as SVGSVGElement;
    this.el.addEventListener("pointerdown", (e) => this.down(e));
    this.el.addEventListener("pointermove", (e) => this.move(e));
    this.el.addEventListener("pointerup", () => this.up());
    this.el.addEventListener("pointercancel", () => this.up());
    this.el.addEventListener("dblclick", () => this.remove());
    this.el.addEventListener("keydown", (e) => this.key(e));
  }

  /** Krzywa z dokumentu; w trakcie przeciągania pozostaje ta spod wskaźnika. */
  set(p: Point[] | undefined, title: string, label: string, disabled = false) {
    this.disabled = disabled;
    this.el.setAttribute("title", title);
    this.el.setAttribute("aria-label", label);
    this.el.setAttribute("aria-disabled", String(disabled));
    if (!this.drag) this.p = p?.length ? p.map(([x, y]) => [x, y]) : this.straight();
    if (this.at >= this.p.length) this.at = -1;
    this.draw();
  }

  private straight(): Point[] {
    return [[0, 0], [this.max, this.max]];
  }

  private pos(e: PointerEvent): Point {
    const r = this.el.getBoundingClientRect();
    const v = (k: number) => Math.round(Math.min(1, Math.max(0, k)) * this.max);
    return [v((e.clientX - r.left) / r.width), v(1 - (e.clientY - r.top) / r.height)];
  }

  private down(e: PointerEvent) {
    if (this.disabled || e.button !== 0) return;
    const r = this.el.getBoundingClientRect();
    const dist = ([x, y]: Point) => Math.hypot((x / this.max) * r.width - (e.clientX - r.left), (1 - y / this.max) * r.height - (e.clientY - r.top));
    const near = this.p.reduce((a, q, i) => (dist(q) < dist(this.p[a]) ? i : a), 0);
    this.drag = { moved: false };
    this.at = near;
    if (dist(this.p[near]) > GRAB) {
      const q = this.pos(e);
      const same = this.p.findIndex((s) => s[0] === q[0]);
      if (same >= 0) this.at = same;
      else if (this.p.length < MAX_POINTS) {
        const i = this.p.findIndex((s) => s[0] > q[0]);
        this.at = i < 0 ? this.p.length : i;
        this.p.splice(this.at, 0, q);
      }
      this.put(q);
    }
    this.el.setPointerCapture(e.pointerId);
    this.draw();
  }

  private move(e: PointerEvent) {
    if (this.drag) this.put(this.pos(e));
  }

  private up() {
    const moved = this.drag?.moved;
    this.drag = null;
    if (moved) this.host.change(this.p);
  }

  /** Przesuwa wybrany punkt; nie wymija sąsiadów. */
  private put([x, y]: Point) {
    const i = this.at;
    const lo = i > 0 ? this.p[i - 1][0] + 1 : 0;
    const hi = i < this.p.length - 1 ? this.p[i + 1][0] - 1 : this.max;
    const q: Point = [Math.min(hi, Math.max(lo, x)), Math.min(this.max, Math.max(0, y))];
    if (this.drag) this.drag.moved = true;
    this.p[i] = q;
    this.draw();
    this.host.input(this.p);
  }

  private remove() {
    if (this.disabled || this.at <= 0 || this.at >= this.p.length - 1) return;
    this.p.splice(this.at, 1);
    this.at = -1;
    this.draw();
    this.host.change(this.p);
  }

  private key(e: KeyboardEvent) {
    if (this.disabled) return;
    const step = e.shiftKey ? 10 : 1;
    const d = ({ ArrowLeft: [-step, 0], ArrowRight: [step, 0], ArrowUp: [0, step], ArrowDown: [0, -step] } as Record<string, Point>)[e.key];
    if (d) {
      if (this.at < 0) this.at = 0;
      this.put([this.p[this.at][0] + d[0], this.p[this.at][1] + d[1]]);
      this.host.change(this.p);
    } else if (e.key === "PageDown" || e.key === "PageUp") {
      this.at = (this.at + (e.key === "PageDown" ? 1 : this.p.length - 1) + this.p.length) % this.p.length;
      this.draw();
    } else if (e.key === "Delete" || e.key === "Backspace") {
      this.remove();
    } else {
      return;
    }
    e.preventDefault();
    e.stopPropagation();
  }

  private draw() {
    const k = 255 / this.max;
    const grid = [1, 2, 3].map((i) => `M${i * 63.75} 0V255M0 ${i * 63.75}H255`).join("");
    const line = Array.from({ length: 129 }, (_, i) => (i * 255) / 128).map((x, i) => `${i ? "L" : "M"}${x.toFixed(1)} ${(255 - curveAt(this.p, x / k) * k).toFixed(1)}`).join("");
    const title = svg("title", {});
    title.textContent = this.el.getAttribute("title") ?? "";
    this.el.replaceChildren(title,
      svg("rect", { width: 255, height: 255, class: "curve-bg" }),
      svg("path", { d: grid, class: "curve-grid" }),
      svg("path", { d: "M0 255L255 0", class: "curve-grid" }),
      svg("path", { d: line, class: "curve-line" }),
      ...this.p.map(([x, y], i) => svg("circle", { cx: x * k, cy: 255 - y * k, r: i === this.at ? 8 : 6, class: i === this.at ? "curve-point on" : "curve-point" })));
  }
}
