// Okno Podgląd (REQ-03-046): tor głowicy z `plan.preview` z odtwarzaniem — suwak
// czasu i prędkość (REQ-09-001), przejazdy (002), kolejność (003), kerf (004,
// REQ-07-030), kierunek (005), punkty startowe (006) i „rozpocznij od tego
// miejsca” (013). Sterowanie to polecenia okna `preview.*` (REQ-01-029).

import { h, num, parseNum } from "./dom";
import { displayColor } from "./renderer";
import { hexToRgb } from "./scene";
import { getLang, t } from "./i18n";

/** Laser i materiał symulacji (`plan.burn`), wartości startowe jak w rdzeniu. */
const LASER = { watts: 10, spot: 0.1, heat: 0.4, spread: 0.2, dose: 0.5 };
type Laser = typeof LASER;
const LASER_UNITS: Record<keyof Laser, string> = { watts: "W", spot: "mm", heat: "mm", spread: "", dose: "J/mm²" };
const LASER_KEY = "bc.burn";
const local = (v: number) => (getLang() === "pl" ? num(v).replace(".", ",") : num(v));

interface Burn {
  energy: number;
  max_dose: number;
  bbox: [number, number, number, number];
  size: [number, number];
  png: string;
}

interface Seg {
  /** Numer odcinka w zadaniu (wiersz obrazu to jeden odcinek podglądu). */
  index: number;
  op: number;
  kind: "travel" | "cut" | "dwell";
  from: [number, number];
  to: [number, number];
  power: number;
  t0: number;
  t1: number;
  dir: [number, number] | null;
}

interface PreviewData {
  total_s: number;
  ops: { layer: number; label: string; pass: number; passes: number; color: string; mode: string }[];
  segments: Seg[];
  parts: { index: number; op: number; segment: number; start: [number, number] }[];
  kerf: { layer: number; object: number; points: [number, number][]; closed: boolean }[];
  kerf_width: number[];
  /** Przetworzone obrazy zadania; rogi od lewego dolnego przeciwnie do ruchu wskazówek. */
  images?: PlanImage[];
}

interface PlanImage {
  object: number;
  layer: number;
  corners: [number, number][];
  grid: [number, number];
  size: [number, number];
  png: string;
}

/** Miniatura w kolorze warstwy: czarne piksele kryją, białe są przezroczyste. */
async function tinted(im: PlanImage, color: string): Promise<HTMLCanvasElement> {
  const el = new Image();
  el.src = `data:image/png;base64,${im.png}`;
  await el.decode();
  const c = h("canvas", { width: im.size[0], height: im.size[1] });
  const g = c.getContext("2d")!;
  g.drawImage(el, 0, 0);
  const px = g.getImageData(0, 0, c.width, c.height);
  const [r, gr, b] = displayColor(hexToRgb(color));
  for (let i = 0; i < px.data.length; i += 4) px.data.set([r * 255, gr * 255, b * 255, 255 - px.data[i]], i);
  g.putImageData(px, 0, 0);
  return c;
}

export interface PreviewHost {
  rpc: { execute<T = any>(id: string, params?: unknown): Promise<T> };
  exec(id: string, params?: unknown): unknown;
  /** „Rozpocznij od tego miejsca” — `job.start {from_segment}`. */
  startFrom(segment: number): Promise<void>;
  /** Kontury projektu obiektów (płaskie x,y w mm) — odniesienie dla kerfu. */
  designOutlines(ids: number[]): { points: number[]; closed: boolean }[];
  modal: boolean;
}

/** Kolor warstwy widoczny na tle podglądu (jak na kanwie edytora). */
function layerColor(hex: string): string {
  const [r, g, b] = displayColor(hexToRgb(hex));
  return `rgb(${Math.round(r * 255)}, ${Math.round(g * 255)}, ${Math.round(b * 255)})`;
}

export const SPEEDS = [1, 2, 5, 10, 50, 100, 500];

const TOGGLES = ["travel", "order", "kerf", "direction", "starts"] as const;
type Toggle = (typeof TOGGLES)[number];

function hms(s: number): string {
  const v = Math.max(0, Math.round(s));
  const p = (n: number) => String(n).padStart(2, "0");
  return `${p(Math.floor(v / 3600))}:${p(Math.floor(v / 60) % 60)}:${p(v % 60)}`;
}

export class Preview {
  state = {
    open: false,
    time: 0,
    total: 0,
    speed: 10,
    playing: false,
    travel: true,
    order: true,
    kerf: true,
    direction: true,
    starts: true,
    /** Symulacja wypalenia zamiast toru (REQ-09-007). */
    burn: false,
    /** Segment w bieżącym czasie. */
    segment: 0,
    /** Położenie głowicy w bieżącym czasie (mm). */
    head: [0, 0] as [number, number],
  };
  /** Liczba narysowanych elementów (diagnostyka, testy). */
  stats = { cut: 0, travel: 0, arrows: 0, starts: 0, labels: 0, kerf: 0, images: 0, burn: 0, kerfWidthMm: [] as number[] };
  /** Ostatni wynik symulacji. */
  burn: Burn | null = null;
  data: PreviewData | null = null;
  private root: HTMLElement | null = null;
  private canvas = h("canvas", { class: "preview-canvas", "data-testid": "preview-canvas" });
  private slider = h("input", { type: "range", min: "0", max: "1", step: "any", "data-testid": "preview-slider", "data-command": "preview.set" });
  private timeLabel = h("span", { "data-testid": "preview-time", class: "preview-time" });
  private playBtn = h("button", { "data-testid": "preview-play", "data-command": "preview.set" });
  private raf = 0;
  private last = 0;
  private selectionOnly = false;
  private loading: Promise<void> | null = null;
  private laser: Laser = { ...LASER };
  private burnImage: HTMLImageElement | null = null;
  private burnError = "";
  private burnAsked = 0;
  private burnBox = h("div", { class: "preview-burn" });
  private pictures: { im: PlanImage; canvas: HTMLCanvasElement }[] = [];

  constructor(private host: PreviewHost) {
    try {
      const saved = JSON.parse(localStorage.getItem(LASER_KEY) ?? "{}");
      for (const k of Object.keys(LASER) as (keyof Laser)[]) if (typeof saved?.[k] === "number") this.laser[k] = saved[k];
    } catch {
      // uszkodzony zapis: wartości startowe
    }
    this.slider.addEventListener("input", () => this.host.exec("preview.set", { time: Number(this.slider.value) }));
  }

  /** Polecenie `preview.open`. */
  open(p: { selection_only?: boolean }) {
    this.selectionOnly = Boolean(p.selection_only);
    this.state.open = true;
    this.state.playing = false;
    this.loading = this.load(true);
    return this.public();
  }

  close() {
    this.state.open = false;
    this.state.playing = false;
    cancelAnimationFrame(this.raf);
    this.raf = 0;
    this.root?.remove();
    this.root = null;
    this.host.modal = false;
    return {};
  }

  /** Dokument się zmienił: przeliczenie podglądu (okno otwarte). */
  refresh() {
    if (this.state.open && !this.loading) this.loading = this.load(false);
  }

  private async load(reset: boolean) {
    try {
      this.data = await this.host.rpc.execute<PreviewData>("plan.preview", this.selectionOnly ? { selection_only: true } : {});
    } catch (e) {
      this.data = { total_s: 0, ops: [], segments: [], parts: [], kerf: [], kerf_width: [] };
    }
    try {
      const colors = new Map(this.data.ops.map((o) => [o.layer, o.color]));
      this.pictures = await Promise.all((this.data.images ?? []).map(async (im) => ({ im, canvas: await tinted(im, colors.get(im.layer) ?? "#ffffff") })));
    } catch {
      this.pictures = [];
    } finally {
      this.loading = null;
    }
    if (!this.state.open) return;
    this.state.total = this.data.total_s;
    if (reset || this.state.time > this.state.total) this.state.time = this.state.total;
    this.build();
    this.draw();
    if (this.state.burn) await this.simulate();
  }

  /** Symulacja wypalenia; starsza odpowiedź nie zastępuje nowszej. */
  private async simulate() {
    const n = ++this.burnAsked;
    this.burnError = "";
    try {
      const r = await this.host.rpc.execute<Burn>("plan.burn", { selection_only: this.selectionOnly, laser: this.laser });
      const img = new Image();
      img.src = `data:image/png;base64,${r.png}`;
      await img.decode();
      if (n !== this.burnAsked) return;
      [this.burn, this.burnImage] = [r, img];
    } catch (e) {
      if (n !== this.burnAsked) return;
      [this.burn, this.burnImage] = [null, null];
      this.burnError = String((e as Error).message ?? e);
    }
    this.burnLabels();
    this.draw();
  }

  private burnLabels() {
    const put = (id: string, text: string) => {
      const e = this.burnBox.querySelector(`[data-testid="${id}"]`);
      if (e) e.textContent = text;
    };
    put("preview-burn-info", this.burn ? t("preview-burn-result", { energy: local(Math.round(this.burn.energy * 100) / 100), dose: local(Math.round(this.burn.max_dose * 100) / 100) }) : "");
    put("preview-burn-error", this.burnError);
  }

  /** Pola lasera i materiału pod podglądem symulacji. */
  private burnPanel() {
    if (!this.state.burn) return this.burnBox.replaceChildren();
    const field = (k: keyof Laser) => {
      const el = h("input", { type: "text", inputmode: "decimal", class: "short", value: local(this.laser[k]), "data-testid": `preview-${k}`, "data-command": "plan.burn", title: t(`preview-${k}.title`), "aria-label": t(`preview-${k}`), autocomplete: "off" });
      const commit = () => {
        const v = parseNum(el.value);
        if (!el.value.trim() || v === null) {
          this.burnError = t("td-bad-number", { field: t(`preview-${k}`) });
          return this.burnLabels();
        }
        if (v === this.laser[k]) return;
        this.laser = { ...this.laser, [k]: v };
        void this.simulate().then(() => {
          if (!this.burnError) localStorage.setItem(LASER_KEY, JSON.stringify(this.laser));
        });
      };
      el.addEventListener("change", commit);
      el.addEventListener("keydown", (e: KeyboardEvent) => {
        if (e.key === "Enter") commit();
      });
      return h("label", { class: "opt", title: t(`preview-${k}.title`) }, t(`preview-${k}`), el, LASER_UNITS[k] ? h("span", { class: "muted" }, LASER_UNITS[k]) : null);
    };
    this.burnBox.replaceChildren(
      h("div", { class: "row wrap" }, ...(Object.keys(LASER) as (keyof Laser)[]).map(field)),
      h("p", { class: "muted", "data-testid": "preview-burn-note" }, t("preview-burn-note")),
      h("p", { role: "status", "data-testid": "preview-burn-info" }),
      h("p", { class: "error", role: "alert", "data-testid": "preview-burn-error" }));
    this.burnLabels();
  }

  /** Polecenie `preview.set`. */
  set(p: Record<string, unknown>) {
    if (!this.state.open) throw new Error("okno Podgląd jest zamknięte — preview.open");
    const s = this.state;
    if (p.time !== undefined) {
      const v = Number(p.time);
      if (typeof p.time !== "number" || !Number.isFinite(v) || v < 0) throw new Error("time: ≥ 0");
      s.time = Math.min(v, s.total);
    }
    if (p.speed !== undefined) {
      const v = p.speed;
      if (typeof v !== "number" || !(v >= 1 && v <= 1000)) throw new Error("speed: 1–1000");
      s.speed = v;
    }
    for (const k of TOGGLES) {
      if (p[k] === undefined) continue;
      if (typeof p[k] !== "boolean") throw new Error(`${k}: true/false`);
      s[k] = p[k] as boolean;
    }
    if (p.burn !== undefined) {
      if (typeof p.burn !== "boolean") throw new Error("burn: true/false");
      if (p.burn !== s.burn) {
        s.burn = p.burn;
        if (s.burn) s.playing = false;
        this.burnPanel();
        if (s.burn) void this.simulate();
      }
    }
    if (p.playing !== undefined) {
      if (typeof p.playing !== "boolean") throw new Error("playing: true/false");
      if (p.playing && s.time >= s.total) s.time = 0;
      s.playing = p.playing;
      if (s.playing) this.play();
    }
    this.syncControls();
    this.draw();
    return this.public();
  }

  /** Czas początku części `i` (od 0) w kolejności cięcia. */
  partTime(i: number): number {
    const d = this.data;
    const part = d?.parts[i];
    return part ? d!.segments[part.segment].t0 : 0;
  }

  private public() {
    const s = this.state;
    return { open: s.open, time: s.time, total: s.total, speed: s.speed, playing: s.playing, segment: s.segment };
  }

  private play() {
    cancelAnimationFrame(this.raf);
    this.last = performance.now();
    const step = (now: number) => {
      const s = this.state;
      if (!s.playing || !s.open) return;
      s.time = Math.min(s.total, s.time + ((now - this.last) / 1000) * s.speed);
      this.last = now;
      if (s.time >= s.total) s.playing = false;
      this.syncControls();
      this.draw();
      if (s.playing) this.raf = requestAnimationFrame(step);
    };
    this.raf = requestAnimationFrame(step);
  }

  private build() {
    if (this.root) {
      this.syncControls();
      return;
    }
    this.host.modal = true;
    const toggle = (k: Toggle | "burn") =>
      h("label", { class: "opt", title: t(`preview-${k}`) },
        h("input", { type: "checkbox", checked: this.state[k], "data-testid": `preview-${k}`, "data-command": "preview.set", title: t(`preview-${k}`), "aria-label": t(`preview-${k}`),
          onchange: (e: Event) => this.host.exec("preview.set", { [k]: (e.target as HTMLInputElement).checked }) }),
        t(`preview-${k}`));
    const speed = h("select", { "data-testid": "preview-speed", "data-command": "preview.set", title: t("preview-speed"), "aria-label": t("preview-speed"),
      onchange: (e: Event) => this.host.exec("preview.set", { speed: Number((e.target as HTMLSelectElement).value) }) },
      ...SPEEDS.map((v) => h("option", { value: String(v), selected: v === this.state.speed }, `×${v}`)));
    this.playBtn.onclick = () => this.host.exec("preview.set", { playing: !this.state.playing });
    const box = h("div", { class: "dialog preview", role: "dialog", tabindex: -1, "aria-label": t("preview-title") },
      h("div", { class: "row" }, h("h2", {}, t("preview-title")), h("span", { class: "muted", "data-testid": "preview-summary" }, this.summary())),
      this.canvas,
      h("div", { class: "row" }, this.playBtn, this.slider, this.timeLabel, speed),
      h("div", { class: "row wrap" }, ...TOGGLES.map(toggle), toggle("burn")),
      this.burnBox,
      h("div", { class: "row" },
        h("button", { "data-testid": "preview-start-here", "data-command": "job.start", class: "start-btn", title: t("preview-start-here.title"), "aria-label": t("preview-start-here"),
          onclick: () => void this.host.startFrom(this.state.segment) }, t("preview-start-here")),
        h("button", { "data-testid": "preview-close", "data-command": "preview.close", title: t("dialog-close"), onclick: () => this.host.exec("preview.close") }, t("dialog-close"))),
    );
    this.root = h("div", { class: "dialog-backdrop", "data-testid": "preview-dialog" }, box);
    this.root.addEventListener("keydown", (e: KeyboardEvent) => {
      e.stopPropagation();
      if (e.key === "Escape") this.host.exec("preview.close");
    });
    document.body.append(this.root);
    // fokus w oknie: Esc zamyka także po otwarciu przyciskiem spoza okna
    box.focus({ preventScroll: true });
    new ResizeObserver(() => this.draw()).observe(this.canvas);
    this.burnPanel();
    this.syncControls();
  }

  private summary(): string {
    const d = this.data;
    if (!d) return "";
    return t("preview-summary", { time: hms(d.total_s), parts: d.parts.length, ops: d.ops.length });
  }

  private syncControls() {
    const s = this.state;
    this.slider.max = String(Math.max(s.total, 0.01));
    this.slider.value = String(s.time);
    this.slider.title = t("preview-slider");
    this.slider.setAttribute("aria-label", t("preview-slider"));
    this.playBtn.textContent = s.playing ? "⏸" : "▶";
    this.playBtn.title = t(s.playing ? "preview-pause" : "preview-play");
    this.playBtn.setAttribute("aria-label", this.playBtn.title);
    // symulacja pokazuje całe zadanie naraz: suwak i nakładki toru nic by nie zmieniały
    for (const e of [this.slider, this.playBtn]) e.disabled = s.burn;
    for (const id of ["speed", "start-here"]) {
      const e = this.root?.querySelector<HTMLSelectElement | HTMLButtonElement>(`[data-testid="preview-${id}"]`);
      if (e) e.disabled = s.burn;
    }
    for (const k of [...TOGGLES, "burn"] as const) {
      const e = this.root?.querySelector<HTMLInputElement>(`[data-testid="preview-${k}"]`);
      if (!e) continue;
      e.checked = s[k];
      e.disabled = s.burn && k !== "burn";
    }
    this.timeLabel.textContent = `${hms(s.time)} / ${hms(s.total)}`;
  }

  /** Obrazy: cały wynik blado, wypalone wiersze w pełnym kolorze. */
  private drawImages(ctx: CanvasRenderingContext2D | null, X: (p: [number, number]) => number, Y: (p: [number, number]) => number, k: number) {
    const d = this.data!;
    for (const { im, canvas } of this.pictures) {
      this.stats.images++;
      if (!ctx) continue;
      const [bl, , tr, tl] = im.corners.map((p) => [X(p), Y(p)]);
      const [w, ht] = im.size;
      const paint = (alpha: number) => {
        ctx.save();
        ctx.globalAlpha = alpha;
        // piksel miniatury → ekran: wiersze od górnej krawędzi
        ctx.transform((tr[0] - tl[0]) / w, (tr[1] - tl[1]) / w, (bl[0] - tl[0]) / ht, (bl[1] - tl[1]) / ht, tl[0], tl[1]);
        ctx.drawImage(canvas, 0, 0);
        ctx.restore();
      };
      paint(0.2);
      const pitch = (Math.hypot(im.corners[3][0] - im.corners[0][0], im.corners[3][1] - im.corners[0][1]) / im.grid[1]) * k;
      ctx.save();
      ctx.beginPath();
      for (const q of d.segments) {
        if (q.t0 > this.state.time) break;
        if (q.kind !== "cut" || !q.dir || d.ops[q.op]?.mode !== "image" || d.ops[q.op].layer !== im.layer) continue;
        const f = q.t1 > q.t0 ? Math.min(1, (this.state.time - q.t0) / (q.t1 - q.t0)) : 1;
        const [x0, y0] = [X(q.from), Y(q.from)];
        const [x1, y1] = [x0 + (X(q.to) - x0) * f, y0 + (Y(q.to) - y0) * f];
        // pas o szerokości wiersza (z zapasem na zaokrąglenie)
        const m = Math.max(pitch, 1) / 2 + 0.3;
        const [nx, ny] = [q.dir[1] * m, q.dir[0] * m];
        ctx.moveTo(x0 + nx, y0 + ny);
        ctx.lineTo(x1 + nx, y1 + ny);
        ctx.lineTo(x1 - nx, y1 - ny);
        ctx.lineTo(x0 - nx, y0 - ny);
        ctx.closePath();
      }
      ctx.clip();
      paint(1);
      ctx.restore();
    }
  }

  /** Rysuje tor do bieżącego czasu (2D, oś Y w górę). */
  draw() {
    const d = this.data;
    const s = this.state;
    const st = { cut: 0, travel: 0, arrows: 0, starts: 0, labels: 0, kerf: 0, images: 0, burn: 0, kerfWidthMm: [] as number[] };
    this.stats = st;
    if (!d) return;
    // głowica i segment w bieżącym czasie
    let seg = 0;
    while (seg < d.segments.length - 1 && d.segments[seg].t1 < s.time) seg++;
    const g = d.segments[seg];
    s.segment = g?.index ?? 0;
    if (g) {
      const f = g.t1 > g.t0 ? Math.min(1, Math.max(0, (s.time - g.t0) / (g.t1 - g.t0))) : 1;
      s.head = [g.from[0] + (g.to[0] - g.from[0]) * f, g.from[1] + (g.to[1] - g.from[1]) * f];
    }
    if (s.kerf) st.kerfWidthMm = [...d.kerf_width];
    const c = this.canvas;
    const dpr = window.devicePixelRatio || 1;
    const cw = Math.max(1, c.clientWidth);
    const ch = Math.max(1, c.clientHeight);
    if (c.width !== Math.round(cw * dpr) || c.height !== Math.round(ch * dpr)) {
      c.width = Math.round(cw * dpr);
      c.height = Math.round(ch * dpr);
    }
    const ctx = c.getContext("2d");
    // dopasowanie: ramka toru i kerfu
    let b = [Infinity, Infinity, -Infinity, -Infinity];
    const grow = (p: [number, number]) => {
      b = [Math.min(b[0], p[0]), Math.min(b[1], p[1]), Math.max(b[2], p[0]), Math.max(b[3], p[1])];
    };
    for (const q of d.segments) {
      grow(q.from);
      grow(q.to);
    }
    for (const k of d.kerf) k.points.forEach(grow);
    if (s.burn && this.burn) b = [...this.burn.bbox];
    if (!Number.isFinite(b[0])) b = [0, 0, 1, 1];
    const pad = 16;
    const k = Math.min((cw - 2 * pad) / Math.max(b[2] - b[0], 1e-6), (ch - 2 * pad) / Math.max(b[3] - b[1], 1e-6));
    const ox = (cw - (b[2] - b[0]) * k) / 2;
    const oy = (ch - (b[3] - b[1]) * k) / 2;
    const X = (p: [number, number]) => ox + (p[0] - b[0]) * k;
    const Y = (p: [number, number]) => ch - oy - (p[1] - b[1]) * k;
    const css = getComputedStyle(document.documentElement);
    const muted = css.getPropertyValue("--muted").trim() || "#888";
    if (ctx) {
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      ctx.fillStyle = css.getPropertyValue("--bg").trim() || "#111";
      ctx.fillRect(0, 0, cw, ch);
      ctx.lineCap = "round";
      ctx.lineJoin = "round";
    }
    if (s.burn) {
      if (!this.burn || !this.burnImage) return;
      st.burn = 1;
      const [x0, y0, x1, y1] = this.burn.bbox;
      ctx?.drawImage(this.burnImage, X([x0, y1]), Y([x0, y1]), (x1 - x0) * k, (y1 - y0) * k);
      return;
    }
    // kerf (REQ-07-030): linia projektu jako odniesienie, cięcie w szerokości wiązki
    if (s.kerf && d.kerf.length) {
      st.kerf = d.kerf.length;
      if (ctx) {
        const ids = [...new Set(d.kerf.map((o) => o.object))];
        ctx.strokeStyle = css.getPropertyValue("--text").trim() || "#ddd";
        ctx.globalAlpha = 0.55;
        ctx.lineWidth = 1;
        ctx.setLineDash([2, 3]);
        for (const o of this.host.designOutlines(ids)) {
          ctx.beginPath();
          for (let i = 0; i + 1 < o.points.length; i += 2) {
            const p: [number, number] = [o.points[i], o.points[i + 1]];
            if (i) ctx.lineTo(X(p), Y(p));
            else ctx.moveTo(X(p), Y(p));
          }
          if (o.closed) ctx.closePath();
          ctx.stroke();
        }
        ctx.setLineDash([]);
        ctx.globalAlpha = 1;
      }
    }
    this.drawImages(ctx, X, Y, k);
    // segmenty do bieżącego czasu
    for (let i = 0; i < d.segments.length; i++) {
      const q = d.segments[i];
      if (q.t0 > s.time) break;
      const f = q.t1 > q.t0 ? Math.min(1, (s.time - q.t0) / (q.t1 - q.t0)) : 1;
      const end: [number, number] = [q.from[0] + (q.to[0] - q.from[0]) * f, q.from[1] + (q.to[1] - q.from[1]) * f];
      if (q.kind === "travel") {
        if (!s.travel || (q.from[0] === q.to[0] && q.from[1] === q.to[1])) continue;
        st.travel++;
        if (!ctx) continue;
        ctx.strokeStyle = muted;
        ctx.globalAlpha = 0.7;
        ctx.lineWidth = 1;
        ctx.setLineDash([3, 4]);
        ctx.beginPath();
        ctx.moveTo(X(q.from), Y(q.from));
        ctx.lineTo(X(end), Y(end));
        ctx.stroke();
        ctx.setLineDash([]);
        ctx.globalAlpha = 1;
      } else if (q.kind === "cut" && q.power > 0) {
        st.cut++;
        // wiersze obrazów rysuje drawImages
        if (!ctx || d.ops[q.op]?.mode === "image") continue;
        const width = s.kerf ? (d.kerf_width[q.op] ?? 0) * k : 0;
        ctx.strokeStyle = layerColor(d.ops[q.op]?.color ?? "#ffffff");
        // szerokość cięcia (2 × kerf) półprzezroczysta, linia środka wiązki cienka
        if (width > 1.5) {
          ctx.globalAlpha = 0.45;
          ctx.lineWidth = width;
          ctx.beginPath();
          ctx.moveTo(X(q.from), Y(q.from));
          ctx.lineTo(X(end), Y(end));
          ctx.stroke();
          ctx.globalAlpha = 1;
        }
        ctx.lineWidth = 1.5;
        ctx.beginPath();
        ctx.moveTo(X(q.from), Y(q.from));
        ctx.lineTo(X(end), Y(end));
        ctx.stroke();
      }
    }
    // części: kierunek, punkty startowe, kolejność
    const labels = new Map<string, { at: [number, number]; text: string[] }>();
    const arrow = (q: Seg, f: number) => {
      st.arrows++;
      if (!ctx || !q.dir) return;
      const m: [number, number] = [q.from[0] + (q.to[0] - q.from[0]) * f, q.from[1] + (q.to[1] - q.from[1]) * f];
      const [ux, uy] = [q.dir[0], -q.dir[1]];
      const [mx, my] = [X(m), Y(m)];
      const a = 6;
      ctx.fillStyle = css.getPropertyValue("--accent").trim() || "#5af";
      ctx.beginPath();
      ctx.moveTo(mx + ux * a, my + uy * a);
      ctx.lineTo(mx - ux * a - uy * a * 0.7, my - uy * a + ux * a * 0.7);
      ctx.lineTo(mx - ux * a + uy * a * 0.7, my - uy * a - ux * a * 0.7);
      ctx.closePath();
      ctx.fill();
    };
    for (const p of d.parts) {
      const q = d.segments[p.segment];
      if (!q || q.t0 > s.time) continue;
      if (s.direction) {
        // strzałki wzdłuż części co ~90 px (co najmniej jedna)
        let run = 45;
        let placed = false;
        for (let i = p.segment; i < d.segments.length; i++) {
          const g = d.segments[i];
          if (g.kind !== "cut" || g.op !== q.op || g.t0 > s.time || (i > p.segment && d.parts.some((x) => x.segment === i))) break;
          const len = Math.hypot(X(g.to) - X(g.from), Y(g.to) - Y(g.from));
          let at = run;
          while (at < len) {
            arrow(g, at / len);
            placed = true;
            at += 90;
          }
          run = at - len;
        }
        if (!placed && q.dir) arrow(q, 0.5);
      }
      if (s.starts) {
        st.starts++;
        if (ctx) {
          ctx.fillStyle = "#3ddc84";
          ctx.beginPath();
          ctx.arc(X(p.start), Y(p.start), 4, 0, Math.PI * 2);
          ctx.fill();
        }
      }
      if (s.order) {
        // kilka przejść z tego samego punktu: jeden napis „1, 3”
        const near = [...labels.values()].find((l) => Math.hypot(X(l.at) - X(p.start), Y(l.at) - Y(p.start)) < 14);
        if (near) near.text.push(String(p.index));
        else labels.set(String(p.index), { at: p.start, text: [String(p.index)] });
      }
    }
    st.labels = labels.size;
    if (ctx) {
      ctx.font = "600 12px system-ui, sans-serif";
      for (const l of labels.values()) {
        const txt = l.text.join(", ");
        const [x, y] = [X(l.at) + 7, Y(l.at) - 7];
        ctx.fillStyle = "rgba(0, 0, 0, 0.55)";
        ctx.fillRect(x - 2, y - 11, ctx.measureText(txt).width + 4, 14);
        ctx.fillStyle = "#fff";
        ctx.fillText(txt, x, y);
      }
    }
    // głowica
    if (ctx && g) {
      ctx.strokeStyle = "#ff4040";
      ctx.lineWidth = 1.5;
      const [hx, hy] = [X(s.head), Y(s.head)];
      ctx.beginPath();
      ctx.arc(hx, hy, 5, 0, Math.PI * 2);
      ctx.moveTo(hx - 9, hy);
      ctx.lineTo(hx + 9, hy);
      ctx.moveTo(hx, hy - 9);
      ctx.lineTo(hx, hy + 9);
      ctx.stroke();
    }
  }
}
