// Okno „Obraz” (M4.2, ADR 0017): tryb i korekty zapisywane od razu poleceniem
// `image.set`, przycięcie, maska, zapis bitmapy i podgląd siatki lasera 1:1
// (REQ-06-042) — te same piksele, które wypali zadanie. M4.3 (ADR 0018): tryby Halftone,
// Sketch i Pulse, krzywe, ostrzenie, kalibracja dwoma punktami, bitmapa z zaznaczenia.

import { CurveEditor, Point } from "./curve";
import { h, num } from "./dom";
import { fileDialog, FileType } from "./filedialog";
import { getLang, t } from "./i18n";
import type { SceneObject } from "./scene";
import { ToolDialog, ToolDialogHost } from "./tooldialog";

/** Obrazy rozpoznawane przez rdzeń (ADR 0017 §3). */
export const IMAGE_EXT = ["png", "jpg", "jpeg", "bmp", "gif", "tif", "tiff", "webp", "heic", "heif"];

const MODES = ["dither", "atkinson", "stucki", "jarvis", "sierra", "burkes", "ordered", "newsprint", "halftone", "sketch", "pulse", "threshold", "grayscale", "slice", "depth", "depth16"];
/** Tryby mapy głębi (ADR 0021 §1). */
const DEPTH = ["slice", "depth", "depth16"];
const SHAPES = ["round", "ellipse", "diamond", "line"];
/** Tryby z wyjaśnieniem pod listą. */
const NOTES = ["halftone", "sketch", "pulse", ...DEPTH];
const ZOOMS = [0, 1, 2, 4, 8, 16];
const VIEW = { w: 512, h: 384 };
/** Zakresy suwaków; pole obok przyjmuje dowolną wartość dozwoloną przez polecenie. */
const RANGES: Record<string, [number, number, number]> = { threshold: [0, 255, 1], brightness: [-100, 100, 1], contrast: [-100, 100, 1], gamma: [0.2, 5, 0.05], sharpen: [0, 500, 5], black_point: [0, 254, 1], white_point: [1, 255, 1] };

interface Settings {
  mode: string;
  threshold: number;
  brightness: number;
  contrast: number;
  gamma: number;
  negative: boolean;
  mirror_x: boolean;
  mirror_y: boolean;
  pass_through: boolean;
  sharpen: number;
  sharpen_radius: number;
  equalize: boolean;
  black_point: number;
  white_point: number;
  curve?: Point[];
  power_curve?: Point[];
  halftone: { lpi: number; angle: number; shape: string };
  sketch: { radius: number; strength: number };
  pulse: { cell: number; min: number };
  depth: { relief: number; slices: number; rotate: number; follow_focus: boolean };
  dpi?: number | null;
  crop?: [number, number, number, number] | null;
  mask?: { d: string; invert: boolean } | null;
}

interface Info {
  id: number;
  name: string | null;
  layer: number;
  pixels: [number, number];
  bits: number;
  size: [number, number];
  settings: Settings;
}

interface Shown {
  grid: [number, number];
  tile: [number, number, number, number];
  size: [number, number];
  dpi: number;
  burned: number;
  png: string;
  /** Rogi siatki w mm: lewy dolny, prawy dolny, prawy górny, lewy górny. */
  corners: Point[];
}

type Nested = "halftone" | "sketch" | "pulse" | "depth";

const local = (v: number) => (getLang() === "pl" ? num(v).replace(".", ",") : num(v));
const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));

export class ImagesDialog extends ToolDialog {
  private id: number | null = null;
  private info: Info | null = null;
  /** Wpisany, jeszcze niezatwierdzony tekst pól — przeżywa przerysowanie okna. */
  private drafts = new Map<string, string>();
  /** Teksty pól już wysłane: wyjście z pola po Enterze nie wysyła ich drugi raz. */
  private sent = new Map<string, string>();
  /** Pole z odrzuconą wartością: jego tekst znika razem z komunikatem. */
  private bad: string | null = null;
  private message = "";
  private zoom = 1;
  /** Średnica plamki w mm; 0 = same punkty siatki. */
  private spot = 0;
  /** Środek podglądu jako ułamek siatki lasera. */
  private at: [number, number] = [0.5, 0.5];
  private shown: Shown | null = null;
  private canvas = h("canvas", { class: "img-canvas", width: VIEW.w, height: VIEW.h, "data-testid": "img-canvas" });
  /** Kolejka zmian: szybkie kolejne edycje nie giną i nie blokują pól. */
  private queue: Promise<unknown> = Promise.resolve();
  private previewing = false;
  private previewAgain = false;
  /** Zakres głębokości z podglądu reliefu, mm. */
  private depths: [number, number] = [0, 0];
  private trial: Partial<Settings> | null = null;
  private drawing = false;
  /** Numer ostatniego odczytu: spóźniona odpowiedź nie cofa nowszych ustawień. */
  private reading = 0;
  /** Wskazane punkty kalibracji (mm); `null` = nie wskazuje. */
  private marks: Point[] | null = null;
  private calDistance = "";
  private maskKeep = false;
  /** Podgląd jako oświetlony relief zamiast siatki lasera. */
  private relief = false;
  /** Próg ostrej krawędzi przy usuwaniu tła; puste = miękka krawędź. */
  private cut = "";
  /** Własny plik modelu; `null` = model z programu. */
  private model: string | null = null;
  private bitmap = { dpi: "254", line: "", keep: false };
  private curves = {
    curve: new CurveEditor(255, "img-curve", "image.set", this.curveHost("curve")),
    power_curve: new CurveEditor(100, "img-power_curve", "image.set", this.curveHost("power_curve")),
  };

  constructor(host: ToolDialogHost) {
    super(host, "img", "images", "images.close");
    this.bindCanvas();
  }

  open() {
    this.message = "";
    this.drafts.clear();
    this.trial = null;
    this.id = this.chosen()?.id ?? null;
    this.info = null;
    this.shown = null;
    this.marks = null;
    this.bitmap.line ||= local(0.1);
    this.show();
    void this.load();
    void this.loadModel();
    return {};
  }

  /** Scena się zmieniła (także z innego klienta albo po cofnięciu). */
  refresh() {
    if (this.root) void this.load();
  }

  /** Liczba różnych poziomów szarości w pokazanym podglądzie (diagnostyka, testy). */
  previewLevels(): number {
    if (!this.shown) return 0;
    const [w, ht] = this.shown.size;
    const px = this.canvas.getContext("2d")!.getImageData(0, 0, Math.min(w, VIEW.w), Math.min(ht, VIEW.h)).data;
    const s = new Set<number>();
    for (let i = 0; i < px.length; i += 4) s.add(px[i]);
    return s.size;
  }

  private objects(): SceneObject[] {
    return (this.host.scene?.objects ?? []).filter((o) => o.type === "image");
  }

  /** Zaznaczony obraz; bez zaznaczenia ostatnio pokazywany albo pierwszy. */
  private chosen(): SceneObject | undefined {
    const all = this.objects();
    const sel = new Set(this.host.scene?.selection ?? []);
    return all.find((o) => sel.has(o.id) && o.id === this.id) ?? all.find((o) => sel.has(o.id)) ?? all.find((o) => o.id === this.id) ?? all[0];
  }

  private async load() {
    const o = this.chosen();
    if (o?.id !== this.id) {
      this.drafts.clear();
      this.at = [0.5, 0.5];
      this.shown = null;
      this.marks = null;
    }
    this.id = o?.id ?? null;
    if (this.id === null) {
      this.info = null;
      return this.redraw();
    }
    const id = this.id;
    const n = ++this.reading;
    try {
      const info = await this.host.rpc.execute<Info>("image.info", { id });
      // w tym czasie mogło się zmienić zaznaczenie albo ruszył nowszy odczyt
      if (this.id !== id || n !== this.reading) return;
      this.info = info;
    } catch (e) {
      if (this.id !== id || n !== this.reading) return;
      this.info = null;
      this.error = String((e as Error).message ?? e);
    }
    this.redraw();
    void this.preview();
  }

  /** Przerysowanie: usuwane pole z fokusem nie może zatwierdzić niedokończonego tekstu. */
  private redraw() {
    this.drawing = true;
    try {
      this.render();
    } finally {
      this.drawing = false;
    }
  }

  /** Polecenie zmieniające dokument, w kolejności zgłoszeń; funkcja liczy parametry tuż przed wysłaniem. */
  private change<T>(id: string, params: object | (() => Promise<object>)): Promise<T | undefined> {
    const run = async () => {
      this.error = "";
      if (this.bad) {
        this.drafts.delete(this.bad);
        this.bad = null;
      }
      this.host.commandLog.push(id);
      try {
        const r = await this.host.rpc.execute<T>(id, typeof params === "function" ? await params() : params);
        await this.host.refresh();
        return r;
      } catch (e) {
        this.error = String((e as Error).message ?? e);
        this.redraw();
        return undefined;
      }
    };
    const p = this.queue.then(run);
    this.queue = p;
    return p;
  }

  private async set(settings: Partial<Settings>) {
    this.trial = null;
    this.message = "";
    return (await this.change("image.set", { ids: [this.id], settings })) !== undefined;
  }

  /** Zmiana jednego pola grupy. Reszta grupy pochodzi z dokumentu po poprzednich zmianach z kolejki. */
  private async setIn(key: Nested, field: string, v: number | string | boolean | null): Promise<boolean> {
    this.trial = null;
    this.message = "";
    const id = this.id;
    let next: Record<string, unknown> = {};
    const r = await this.change("image.set", async () => {
      const now = await this.host.rpc.execute<Info>("image.info", { id });
      next = { ...now.settings[key], [field]: v };
      if (v === null) delete next[field];
      return { ids: [id], settings: { [key]: next } };
    });
    if (r !== undefined && this.info && this.id === id) Object.assign(this.info.settings, { [key]: next });
    return r !== undefined;
  }

  private curveHost(key: "curve" | "power_curve") {
    return {
      input: (p: Point[]) => {
        this.trial = { [key]: p };
        void this.preview();
      },
      change: (p: Point[]) => void this.set({ [key]: p }),
    };
  }

  // ---------- kalibracja ----------

  private pickPoint(u: number, v: number) {
    const [bl, , tr, tl] = this.shown!.corners;
    const marks = this.marks!.length >= 2 ? [] : this.marks!;
    marks.push([tl[0] + u * (tr[0] - tl[0]) + v * (bl[0] - tl[0]), tl[1] + u * (tr[1] - tl[1]) + v * (bl[1] - tl[1])]);
    this.marks = marks;
    this.redraw();
    void this.preview();
  }

  /** Punkty kalibracji na podglądzie całego obrazu. */
  private drawMarks(c: CanvasRenderingContext2D) {
    this.canvas.classList.toggle("pick", this.marks !== null);
    if (!this.marks || this.zoom !== 0 || !this.shown) return;
    const [bl, , tr, tl] = this.shown.corners;
    const [w, ht] = this.shown.size;
    const [ax, ay, bx, by] = [tr[0] - tl[0], tr[1] - tl[1], bl[0] - tl[0], bl[1] - tl[1]];
    const det = ax * by - ay * bx;
    const px = this.marks.map(([x, y]): Point => [(((x - tl[0]) * by - (y - tl[1]) * bx) / det) * w, ((ax * (y - tl[1]) - ay * (x - tl[0])) / det) * ht]);
    c.save();
    c.strokeStyle = "#e5284b";
    c.lineWidth = 2;
    c.beginPath();
    for (const [x, y] of px) {
      c.moveTo(x - 7, y);
      c.lineTo(x + 7, y);
      c.moveTo(x, y - 7);
      c.lineTo(x, y + 7);
    }
    if (px.length === 2) {
      c.moveTo(...px[0]);
      c.lineTo(...px[1]);
    }
    c.stroke();
    c.restore();
  }

  private calInfo(): string {
    const m = this.marks;
    if (!m) return t("img-cal-help");
    if (m.length < 2) return t("img-cal-point", { n: String(m.length + 1) });
    return t("img-cal-measured", { mm: local(Math.round(Math.hypot(m[1][0] - m[0][0], m[1][1] - m[0][1]) * 100) / 100) });
  }

  private calibration(): HTMLElement {
    const ready = this.marks?.length === 2;
    const apply = async () => {
      let distance: number | null;
      try {
        distance = this.number("cal-distance", this.calDistance);
        if (distance === null) throw new Error(t("td-bad-number", { field: t("img-cal-distance") }));
      } catch (e) {
        this.error = (e as Error).message;
        return this.redraw();
      }
      if ((await this.change("image.calibrate", { id: this.id, from: this.marks, distance })) !== undefined) {
        this.marks = null;
        this.calDistance = "";
        this.message = t("img-cal-done");
        this.redraw();
        void this.preview();
      }
    };
    return h("fieldset", { class: "td-group" }, h("legend", {}, t("img-group-cal")),
      h("p", { class: "muted", "data-testid": "img-cal-info" }, this.calInfo()),
      this.text("cal-distance", "image.calibrate", this.calDistance, (v) => (this.calDistance = v), { decimal: true, unit: "mm" }),
      h("div", { class: "row" },
        this.button("cal-pick", "image.calibrate", () => {
          this.marks = this.marks ? null : [];
          this.relief = false;
          this.zoom = 0;
          this.redraw();
          void this.preview();
        }, { pressed: this.marks !== null }),
        this.button("cal-apply", "image.calibrate", () => void apply(), { disabled: !ready })));
  }

  // ---------- bitmapa z zaznaczenia ----------

  private fromSelection(): HTMLElement {
    const b = this.bitmap;
    const make = async () => {
      let p;
      try {
        p = { dpi: this.number("bitmap-dpi", b.dpi) ?? 254, line_width: this.number("bitmap-line", b.line) ?? 0.1, keep: b.keep };
      } catch (e) {
        this.error = (e as Error).message;
        return this.redraw();
      }
      if (await this.change("image.from_selection", p)) {
        this.message = t("img-bitmap-done");
        this.redraw();
      }
    };
    return h("fieldset", { class: "td-group" }, h("legend", {}, t("img-group-bitmap")),
      h("p", { class: "muted" }, t("img-bitmap-help")),
      this.text("bitmap-dpi", "image.from_selection", b.dpi, (v) => (b.dpi = v), { decimal: true }),
      this.text("bitmap-line", "image.from_selection", b.line, (v) => (b.line = v), { decimal: true, unit: "mm" }),
      this.check("bitmap-keep", "image.from_selection", b.keep, (v) => (b.keep = v)),
      h("div", { class: "row" }, this.button("bitmap-make", "image.from_selection", () => void make(), { disabled: !this.host.scene?.selection.length })));
  }

  // ---------- podgląd ----------

  /** Pobiera podgląd; zmiany w trakcie łączą się w jedno kolejne pobranie. */
  private async preview() {
    if (this.previewing) {
      this.previewAgain = true;
      return;
    }
    this.previewing = true;
    try {
      do {
        this.previewAgain = false;
        const id = this.id;
        if (id === null || !this.root) break;
        if (this.relief && DEPTH.includes(this.info?.settings.mode ?? "")) {
          const r = await this.host.rpc.execute<{ width: number; height: number; depth: [number, number]; png: string }>("depth.preview", { id, max_size: VIEW.w, exaggerate: 3, ...(this.trial ? { settings: this.trial } : {}) });
          const img = new Image();
          img.src = `data:image/png;base64,${r.png}`;
          await img.decode();
          if (this.id !== id) continue;
          const c = this.canvas.getContext("2d")!;
          c.fillStyle = "#808080";
          c.fillRect(0, 0, VIEW.w, VIEW.h);
          const k = Math.min(VIEW.w / r.width, VIEW.h / r.height);
          c.drawImage(img, (VIEW.w - r.width * k) / 2, (VIEW.h - r.height * k) / 2, r.width * k, r.height * k);
          this.depths = r.depth;
          this.labels();
          continue;
        }
        const z = Math.max(1, this.zoom);
        const [w, ht] = this.zoom === 0 ? [VIEW.h, VIEW.h] : [Math.ceil(VIEW.w / z), Math.ceil(VIEW.h / z)];
        const g = this.shown?.grid ?? [0, 0];
        const start = (i: 0 | 1, n: number) => Math.round(clamp(this.at[i] * g[i] - n / 2, 0, Math.max(0, g[i] - n)));
        const r = await this.host.rpc.execute<Shown>("image.preview", { id, x: start(0, w), y: start(1, ht), w, h: ht, zoom: this.zoom, spot: this.zoom === 0 ? 0 : this.spot, ...(this.trial ? { settings: this.trial } : {}) });
        const img = new Image();
        img.src = `data:image/png;base64,${r.png}`;
        await img.decode();
        if (this.id !== id) continue;
        // pierwszy podgląd i zmiana siatki: fragment trzeba policzyć dla nowego rozmiaru
        if (r.grid[0] !== g[0] || r.grid[1] !== g[1]) this.previewAgain = true;
        this.shown = r;
        const c = this.canvas.getContext("2d")!;
        c.fillStyle = "#808080";
        c.fillRect(0, 0, VIEW.w, VIEW.h);
        c.drawImage(img, 0, 0);
        this.drawMarks(c);
        this.labels();
      } while (this.previewAgain);
    } catch (e) {
      this.error = String((e as Error).message ?? e);
      this.redraw();
    } finally {
      this.previewing = false;
    }
  }

  private reliefOn() {
    return this.relief && DEPTH.includes(this.info?.settings.mode ?? "");
  }

  private gridText(): string {
    if (this.reliefOn()) return t("img-relief-range", { max: local(Math.round(this.depths[0] * 100) / 100), min: local(Math.round(this.depths[1] * 100) / 100) });
    const s = this.shown;
    return s ? t("img-grid", { grid: `${s.grid[0]} × ${s.grid[1]}`, dpi: local(Math.round(s.dpi * 10) / 10) }) : "";
  }

  private burnedText(): string {
    if (this.reliefOn()) return "";
    return this.shown ? t("img-burned", { n: String(Math.round(this.shown.burned * 100)) }) : "";
  }

  private labels() {
    const put = (id: string, text: string) => {
      const e = this.box?.querySelector(`[data-testid="${id}"]`);
      if (e) e.textContent = text;
    };
    put("img-grid", this.gridText());
    put("img-burned", this.burnedText());
  }

  private bindCanvas() {
    let from: { x: number; y: number; at: [number, number] } | null = null;
    const k = () => {
      const r = this.canvas.getBoundingClientRect();
      return VIEW.w / Math.max(1, r.width);
    };
    this.canvas.addEventListener("pointerdown", (e) => {
      if (!this.shown || this.reliefOn()) return;
      if (this.zoom === 0) {
        // klik w cały obraz: powiększenie tego miejsca
        const r = this.canvas.getBoundingClientRect();
        const [u, v] = [((e.clientX - r.left) * k()) / this.shown.size[0], ((e.clientY - r.top) * k()) / this.shown.size[1]];
        if (this.marks) {
          if (u >= 0 && u <= 1 && v >= 0 && v <= 1) this.pickPoint(u, v);
          return;
        }
        this.at = [clamp(u, 0, 1), clamp(v, 0, 1)];
        this.zoom = 4;
        this.redraw();
        void this.preview();
        return;
      }
      from = { x: e.clientX, y: e.clientY, at: [...this.at] };
      this.canvas.setPointerCapture(e.pointerId);
    });
    this.canvas.addEventListener("pointermove", (e) => {
      if (!from || !this.shown) return;
      const [gw, gh] = this.shown.grid;
      const z = this.zoom / k();
      // środek nie wychodzi poza zakres, w którym fragment się przesuwa
      const lim = (v: number, n: number, view: number) => (n <= view ? 0.5 : clamp(v, view / 2 / n, 1 - view / 2 / n));
      this.at = [lim(from.at[0] - (e.clientX - from.x) / z / gw, gw, VIEW.w / this.zoom), lim(from.at[1] - (e.clientY - from.y) / z / gh, gh, VIEW.h / this.zoom)];
      void this.preview();
    });
    for (const ev of ["pointerup", "pointercancel"]) this.canvas.addEventListener(ev, () => (from = null));
  }

  // ---------- pliki ----------

  private async pick(o: { title: string; action: string; save: boolean; types: FileType[]; command: string; name?: string }) {
    const path = await fileDialog(this.host, o);
    if (this.root) this.host.modal = true;
    return this.root ? path : null;
  }

  private async insert() {
    const path = await this.pick({ title: t("img-insert"), action: t("img-insert-do"), save: false, command: "image.place", types: [{ label: `${t("file-type-image")} (${IMAGE_EXT.map((x) => `.${x}`).join(", ")})`, ext: IMAGE_EXT }] });
    if (path) await this.change("image.place", { path });
  }

  private async insertDepth() {
    const path = await this.pick({ title: t("img-insert-depth"), action: t("img-insert-do"), save: false, command: "depth.add", types: [{ label: `${t("file-type-image")} (${IMAGE_EXT.map((x) => `.${x}`).join(", ")})`, ext: IMAGE_EXT }] });
    if (!path) return;
    const r = await this.change<{ warnings: string[] }>("depth.add", { path });
    if (!r) return;
    this.relief = true;
    this.message = r.warnings.join(" ");
    this.redraw();
    void this.preview();
  }

  private async exportFile() {
    const base = (this.info?.name ?? "").replace(/\.[^.]+$/, "") || t("img-title");
    const path = await this.pick({ title: t("img-export"), action: t("img-export-do"), save: true, name: `${base}-laser.png`, command: "image.export",
      types: ["png", "tif", "bmp", "jpg"].map((x) => ({ label: `${x.toUpperCase()} (.${x})`, ext: [x] })) });
    if (!path) return;
    const r = await this.change<{ path: string; pixels: [number, number] }>("image.export", { id: this.id, path });
    if (r) this.message = t("img-exported", { name: r.path.replace(/^.*[\\/]/, ""), size: `${r.pixels[0]} × ${r.pixels[1]}` });
    this.redraw();
  }

  // ---------- pola ----------

  private attr(id: string, command: string) {
    return { "data-testid": `img-${id}`, "data-command": command, title: t(`img-${id}.title`), "aria-label": t(`img-${id}`) };
  }

  /** Pole liczby zatwierdzane Enterem albo wyjściem z pola. */
  private value(id: string, command: string, current: string, commit: (v: number | null) => Promise<boolean> | boolean, o: { unit?: string; disabled?: boolean; placeholder?: string } = {}) {
    const el = h("input", { type: "text", inputmode: "decimal", class: "short", ...this.attr(id, command), value: this.drafts.get(id) ?? current, disabled: o.disabled, placeholder: o.placeholder, autocomplete: "off", spellcheck: "false" });
    const done = async () => {
      const text = this.drafts.get(id);
      if (this.drawing || text === undefined || this.sent.get(id) === text) return;
      let v: number | null;
      try {
        v = this.number(id, text);
      } catch (e) {
        this.error = String((e as Error).message ?? e);
        return this.redraw();
      }
      // błędna wartość zostaje w polu razem z komunikatem
      this.sent.set(id, text);
      const ok = await commit(v);
      if (this.sent.get(id) === text) this.sent.delete(id);
      this.bad = ok ? null : id;
      if (ok && this.drafts.get(id) === text) {
        this.drafts.delete(id);
        this.redraw();
      }
    };
    el.addEventListener("input", () => this.drafts.set(id, el.value));
    el.addEventListener("change", () => void done());
    el.addEventListener("keydown", (e: KeyboardEvent) => {
      if (e.key === "Enter") void done();
    });
    return h("span", { class: "td-input" }, el, o.unit ? h("span", { class: "unit" }, o.unit) : null);
  }

  private row(id: string, ...el: HTMLElement[]) {
    return h("div", { class: "td-field" }, h("span", {}, t(`img-${id}`)), ...el);
  }

  private tone(id: "threshold" | "brightness" | "contrast" | "gamma" | "sharpen" | "black_point" | "white_point", s: Settings, disabled: boolean) {
    const [min, max, step] = RANGES[id];
    const slider = h("input", { type: "range", min, max, step, value: s[id], ...this.attr(id, "image.set"), "data-testid": `img-${id}-range`, disabled });
    // przesuwanie: tylko podgląd; zapis po puszczeniu suwaka
    slider.addEventListener("input", () => {
      this.trial = { [id]: Number(slider.value) };
      void this.preview();
    });
    slider.addEventListener("change", () => {
      if (this.drawing) return;
      this.drafts.delete(id);
      void this.set({ [id]: Number(slider.value) });
    });
    return this.row(id, slider, this.value(id, "image.set", local(s[id]), (v) => (v === null ? this.set({ [id]: null } as unknown as Partial<Settings>) : this.set({ [id]: v })), { disabled }));
  }

  /** Parametry trybów o własnych ustawieniach. */
  private modeFields(s: Settings, disabled: boolean): HTMLElement[] {
    const num = <K extends Nested>(key: K, field: keyof Settings[K] & string, unit?: string) =>
      this.row(`${key}-${field}`, this.value(`${key}-${field}`, "image.set", local(Number(s[key][field])), (v) => this.setIn(key, field, v), { unit, disabled }));
    if (s.mode === "halftone") {
      const shape = h("select", { ...this.attr("halftone-shape", "image.set"), disabled }, ...SHAPES.map((x) => h("option", { value: x, selected: x === s.halftone.shape }, t(`img-shape-${x}`))));
      shape.addEventListener("change", () => void this.setIn("halftone", "shape", shape.value));
      return [num("halftone", "lpi"), num("halftone", "angle", "°"), this.row("halftone-shape", shape)];
    }
    if (s.mode === "sketch") return [num("sketch", "radius"), num("sketch", "strength")];
    if (s.mode === "pulse") return [num("pulse", "cell", "mm"), num("pulse", "min", "mm")];
    if (DEPTH.includes(s.mode)) {
      const follow = h("input", { type: "checkbox", ...this.attr("depth-follow_focus", "image.set"), checked: s.depth.follow_focus, disabled });
      follow.addEventListener("change", () => void this.setIn("depth", "follow_focus", follow.checked));
      const slice = s.mode === "slice";
      return [
        num("depth", "relief", "mm"),
        ...(slice ? [num("depth", "slices"), num("depth", "rotate", "°"), h("label", { class: "td-check" }, follow, h("span", {}, t("img-depth-follow_focus")))] : []),
      ];
    }
    return [];
  }

  // ---------- usuwanie tła ----------

  private async loadModel() {
    try {
      this.model = (await this.host.rpc.execute<{ path: string | null }>("image.background_model", {})).path;
      this.redraw();
    } catch {
      // bez katalogu preferencji działa tylko model z programu
    }
  }

  private async setModel(path: string | null) {
    const r = await this.change<{ path: string | null }>("image.background_model", { path });
    if (r) this.model = r.path;
    this.redraw();
  }

  private background(): HTMLElement {
    const go = async () => {
      let threshold: number | null;
      try {
        threshold = this.number("bg-cut", this.cut);
      } catch (e) {
        this.error = (e as Error).message;
        return this.redraw();
      }
      this.message = t("img-bg-working");
      this.redraw();
      const r = await this.change<{ kept: number }>("image.remove_background", { id: this.id, ...(threshold === null ? {} : { threshold }) });
      this.message = r ? t("img-bg-done", { n: String(Math.round(r.kept * 100)) }) : "";
      this.redraw();
    };
    const own = async () => {
      const path = await this.pick({ title: t("img-bg-model"), action: t("mat-choose"), save: false, command: "image.background_model", types: [{ label: "ONNX (.onnx)", ext: ["onnx"] }] });
      if (path) await this.setModel(path);
    };
    return h("fieldset", { class: "td-group" }, h("legend", {}, t("img-group-bg")),
      h("p", { class: "muted" }, t("img-bg-help")),
      this.text("bg-cut", "image.remove_background", this.cut, (v) => (this.cut = v), { decimal: true, placeholder: t("img-bg-soft") }),
      h("div", { class: "row" }, this.button("bg-remove", "image.remove_background", () => void go())),
      h("p", { class: "muted", "data-testid": "img-bg-info" }, this.model ? t("img-bg-own", { name: this.model.replace(/^.*[\\/]/, "") }) : t("img-bg-builtin")),
      h("div", { class: "row" },
        this.button("bg-model", "image.background_model", () => void own()),
        this.button("bg-model-reset", "image.background_model", () => void this.setModel(null), { disabled: !this.model })));
  }

  private curveField(id: "curve" | "power_curve", s: Settings, disabled: boolean): HTMLElement {
    this.curves[id].set(s[id], t(`img-${id}.title`), t(`img-${id}`), disabled);
    const box = h("div", { class: "img-curve" });
    box.append(this.curves[id].el);
    return h("div", { class: "img-curve-field" },
      h("div", { class: "row" }, h("span", {}, t(`img-${id}`)), h("span", { class: "grow" }), this.button(`${id}-reset`, "image.set", () => void this.set({ [id]: null } as unknown as Partial<Settings>), { key: "curve-reset", disabled: disabled || !s[id]?.length })),
      box,
      h("p", { class: "muted" }, t(`img-${id}-help`)));
  }

  private flag(id: "equalize" | "negative" | "mirror_x" | "mirror_y" | "pass_through", s: Settings, disabled = false) {
    const el = h("input", { type: "checkbox", ...this.attr(id, "image.set"), checked: s[id], disabled });
    el.addEventListener("change", () => void this.set({ [id]: el.checked }));
    return h("label", { class: "td-check" }, el, h("span", {}, t(`img-${id}`)));
  }

  private crop(): HTMLElement {
    const i = this.info!;
    const c = i.settings.crop ?? [0, 0, ...i.pixels];
    const keys = ["x", "y", "w", "h"] as const;
    const apply = async () => {
      let rect: number[];
      try {
        rect = keys.map((k, n) => Math.round(this.number(`crop-${k}`, this.drafts.get(`crop-${k}`) ?? "") ?? c[n]));
      } catch (e) {
        this.error = String((e as Error).message ?? e);
        this.redraw();
        return false;
      }
      if (rect.some((v) => v < 0)) {
        this.error = t("img-crop-bad");
        this.redraw();
        return false;
      }
      return finish(await this.change("image.crop", { id: this.id, rect }));
    };
    const finish = (r: unknown) => {
      if (r !== undefined) {
        for (const k of keys) this.drafts.delete(`crop-${k}`);
        this.redraw();
      }
      return r !== undefined;
    };
    return h("fieldset", { class: "td-group" }, h("legend", {}, t("img-group-crop")),
      h("div", { class: "img-crop" }, ...keys.map((k, n) => {
        const id = `crop-${k}`;
        const el = h("input", { type: "text", inputmode: "numeric", class: "short", ...this.attr(id, "image.crop"), value: this.drafts.get(id) ?? String(c[n]), autocomplete: "off" });
        el.addEventListener("input", () => this.drafts.set(id, el.value));
        el.addEventListener("keydown", (e: KeyboardEvent) => {
          if (e.key === "Enter") void apply();
        });
        return h("label", {}, h("span", {}, t(`img-${id}`)), el);
      })),
      h("div", { class: "row" },
        this.button("crop-apply", "image.crop", () => void apply()),
        this.button("crop-reset", "image.crop", async () => void finish(await this.change("image.crop", { id: this.id })), { disabled: !i.settings.crop })));
  }

  private mask(): HTMLElement {
    const m = this.info!.settings.mask;
    const sel = new Set(this.host.scene?.selection ?? []);
    const shapes = (this.host.scene?.objects ?? []).filter((o) => sel.has(o.id) && !(o.images?.length)).map((o) => o.id);
    const inv = h("input", { type: "checkbox", ...this.attr("mask-invert", "image.mask"), checked: m?.invert ?? false });
    inv.addEventListener("change", () => void this.change("image.mask", { id: this.id, invert: inv.checked }));
    return h("fieldset", { class: "td-group" }, h("legend", {}, t("img-group-mask")),
      h("p", { class: "muted" }, t(m ? "img-mask-on" : shapes.length ? "img-mask-ready" : "img-mask-help")),
      m ? h("label", { class: "td-check" }, inv, h("span", {}, t("img-mask-invert"))) : null,
      m ? null : this.check("mask-keep", "image.mask", this.maskKeep, (v) => (this.maskKeep = v)),
      h("div", { class: "row" },
        this.button("mask-set", "image.mask", () => void this.change("image.mask", { id: this.id, mask_ids: shapes, keep: this.maskKeep }), { disabled: !shapes.length }),
        this.button("mask-clear", "image.mask", () => void this.change("image.mask", { id: this.id }), { disabled: !m })));
  }

  protected view(): (Node | string)[] {
    const i = this.info;
    const foot = (...extra: HTMLElement[]) => h("div", { class: "row" }, this.button("insert", "image.place", () => void this.insert()), this.button("insert-depth", "depth.add", () => void this.insertDepth()), h("span", { class: "grow" }), ...extra, this.button("close", "images.close", () => this.host.exec("images.close")));
    if (!i) return [h("p", {}, t("img-none")), this.fromSelection(), this.errorLine(), foot()];
    const s = i.settings;
    const layer = this.host.scene?.layers.find((l) => l.index === i.layer);
    const all = this.objects();
    const pass = s.pass_through;
    const mode = h("select", { ...this.attr("mode", "image.set"), disabled: pass }, ...MODES.map((m) => h("option", { value: m, selected: m === s.mode }, t(`img-mode-${m}`))));
    mode.addEventListener("change", () => void this.set({ mode: mode.value }));
    const zoom = h("select", { ...this.attr("zoom", "image.preview") }, ...ZOOMS.map((z) => h("option", { value: z, selected: z === this.zoom }, z ? `${z}:1` : t("img-zoom-all"))));
    zoom.addEventListener("change", () => {
      this.zoom = Number(zoom.value);
      this.redraw();
      void this.preview();
    });
    const spot = this.value("spot", "image.preview", local(this.spot), (v) => {
      if (v === null || v < 0 || v > 10) {
        this.error = t("img-spot-bad");
        this.redraw();
        return false;
      }
      this.error = "";
      this.spot = v;
      this.redraw();
      void this.preview();
      return true;
    }, { unit: "mm" });
    return [
      all.length > 1 ? this.select("which", "selection.set", String(i.id), all.map((o) => ({ value: String(o.id), label: `${o.name ?? t("img-title")} (${o.id})` })), (v) => void this.change("selection.set", { ids: [Number(v)] })) : "",
      h("p", { class: "muted", "data-testid": "img-info" }, t("img-info", { name: i.name ?? t("img-title"), pixels: `${i.pixels[0]} × ${i.pixels[1]} px`, bits: String(i.bits), layer: layer?.name ?? String(i.layer) })),
      layer && layer.mode !== "image" ? h("p", { class: "error", "data-testid": "img-wrong-layer" }, t("img-wrong-layer", { layer: layer.name })) : "",
      h("div", { class: "img-body" },
        h("div", { class: "img-side", "data-scroll": "img-side" },
          h("fieldset", { class: "td-group" }, h("legend", {}, t("img-group-process")),
            this.flag("pass_through", s),
            h("label", { class: "td-field" }, h("span", {}, t("img-mode")), mode),
            NOTES.includes(s.mode) ? h("p", { class: "muted" }, t(`img-note-${s.mode}`)) : "",
            ...this.modeFields(s, pass),
            s.mode === "threshold" ? this.tone("threshold", s, pass) : "",
            this.tone("brightness", s, pass), this.tone("contrast", s, pass), this.tone("gamma", s, pass),
            this.row("dpi", this.value("dpi", "image.set", s.dpi ? local(s.dpi) : "", (v) => this.set({ dpi: v }), { disabled: pass, placeholder: t("img-dpi-layer") })),
            h("div", { class: "img-flags" }, this.flag("negative", s, pass), this.flag("mirror_x", s), this.flag("mirror_y", s))),
          h("fieldset", { class: "td-group" }, h("legend", {}, t("img-group-correct")),
            this.tone("sharpen", s, pass),
            this.row("sharpen_radius", this.value("sharpen_radius", "image.set", local(s.sharpen_radius), (v) => this.set({ sharpen_radius: v } as Partial<Settings>), { disabled: pass })),
            this.flag("equalize", s, pass),
            this.tone("black_point", s, pass), this.tone("white_point", s, pass),
            this.curveField("curve", s, pass),
            s.mode === "grayscale" ? this.curveField("power_curve", s, pass) : ""),
          this.crop(), this.background(), this.mask(), this.calibration(), this.fromSelection()),
        h("div", { class: "img-preview" },
          h("div", { class: "img-bar" },
            DEPTH.includes(s.mode) ? this.check("relief", "depth.preview", this.relief, (v) => {
              this.relief = v;
              this.marks = null;
              this.redraw();
              void this.preview();
            }) : "",
            ...(this.reliefOn() ? [] : [h("label", {}, h("span", {}, t("img-zoom")), zoom), h("label", {}, h("span", {}, t("img-spot")), spot)])),
          this.canvas,
          h("p", { class: "muted" }, h("span", { "data-testid": "img-grid" }, this.gridText()), " ", h("span", { "data-testid": "img-burned" }, this.burnedText())),
          h("p", { class: "muted" }, t(this.reliefOn() ? "img-hint-relief" : this.marks ? "img-hint-cal" : this.zoom === 0 ? "img-hint-all" : this.spot > 0 ? "img-hint-spot" : "img-hint")))),
      this.errorLine(),
      h("p", { class: "img-message", role: "status", "data-testid": "img-message" }, this.message),
      foot(this.button("export", "image.export", () => void this.exportFile())),
    ];
  }
}