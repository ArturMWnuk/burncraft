// Narzędzie tekstu na obszarze roboczym (REQ-04-009, REQ-05-012): pisanie w miejscu kliknięcia,
// ramka przeciągnięciem, edycja istniejącego tekstu. Pisze ukryte pole tekstowe (IME, schowek
// i skróty przeglądarki działają), a litery i kursor rysuje podgląd z `text.layout`.

import { h, parseNum } from "./dom";
import { t } from "./i18n";
import type { Rpc } from "./rpc";
import type { SceneObject } from "./scene";
import type { SnapResult } from "./snap";
import type { Pt, Tool } from "./tools";

export interface TextToolHost {
  rpc: Rpc;
  layer: number;
  /** Punkt świata pod wskaźnikiem, bez przyciągania. */
  pointer(e: MouseEvent): Pt;
  textAt(p: Pt): SceneObject | undefined;
  hasObject(id: number): boolean;
  pickTolerance(): number;
  /** Polecenie hosta; `undefined` = błąd pokazany na pasku stanu. */
  run(id: string, params?: unknown): Promise<unknown>;
  refresh(): Promise<void>;
  /** Zmienił się obiekt w edycji: kanwa ma go ukryć albo pokazać. */
  editingChanged(): void;
  /** Narzędzie, z którego zaczęto edycję dwuklikiem. */
  back(): void;
  fail(message: string): void;
  redraw(): void;
}

export interface FontChoice {
  family: string;
  style: string;
}

export interface TextInfo {
  id: number;
  text: string;
  lines: number;
  overflow: boolean;
  missing_fonts: string[];
  /** Tekst ma pola {nazwa} z danych zmiennych. */
  variable: boolean;
  spec: {
    runs: { text: string; font: FontChoice; size: number; kerning: boolean; ligatures: boolean; features?: string[] }[];
    align: string;
    letter_spacing: number;
    line_spacing: number;
    vertical: boolean;
    weld: boolean;
    warp?: unknown;
    flow: { kind: "point" } | { kind: "frame"; w: number; h: number } | { kind: "path"; object: number; offset: number; flip: boolean };
  };
}

interface Caret {
  index: number;
  x: number;
  y: number;
  height: number;
  angle: number;
}

export interface TextLayout {
  d: string;
  transform: [number, number, number, number, number, number];
  carets: Caret[];
  overflow: boolean;
  missing: string[];
}

interface Editing {
  /** Edytowany obiekt; brak = nowy tekst. */
  id?: number;
  at: Pt;
  frame?: [number, number];
  /** Treść przed edycją. */
  was: string;
  /** Edycja zaczęta dwuklikiem w narzędziu zaznaczania. */
  back: boolean;
}

const KEY = "bc.text";

export interface TextStyle {
  font: string;
  style: string;
  size: number;
}

/** Font i rozmiar nowych tekstów. */
export function loadStyle(): TextStyle {
  const d = { font: "Hershey Sans", style: "Regular", size: 10 };
  try {
    return { ...d, ...JSON.parse(localStorage.getItem(KEY) ?? "{}") };
  } catch {
    return d;
  }
}

export function saveStyle(s: TextStyle) {
  try {
    localStorage.setItem(KEY, JSON.stringify(s));
  } catch {
    // tylko w tej sesji
  }
}

const chars = (s: string) => [...s].length;

/** Kontury SVG (polecenia bezwzględne) jako łamane po transformacji `m`. */
export function flatten(d: string, m: readonly number[], steps = 8): number[][] {
  const out: number[][] = [];
  let line: number[] = [];
  let [x, y, sx, sy] = [0, 0, 0, 0];
  const push = (px: number, py: number) => {
    line.push(m[0] * px + m[2] * py + m[4], m[1] * px + m[3] * py + m[5]);
    [x, y] = [px, py];
  };
  const end = () => {
    if (line.length > 2) out.push(line);
    line = [];
  };
  const tokens = d.match(/[a-zA-Z]|-?(?:\d+\.?\d*|\.\d+)(?:[eE][-+]?\d+)?/g) ?? [];
  let i = 0;
  let cmd = "";
  const n = () => Number(tokens[i++]);
  while (i < tokens.length) {
    if (/^[a-zA-Z]$/.test(tokens[i])) cmd = tokens[i++];
    if (cmd === "M") {
      end();
      push(n(), n());
      [sx, sy] = [x, y];
      cmd = "L";
    } else if (cmd === "L") push(n(), n());
    else if (cmd === "H") push(n(), y);
    else if (cmd === "V") push(x, n());
    else if (cmd === "Q") {
      const [x0, y0, x1, y1, x2, y2] = [x, y, n(), n(), n(), n()];
      for (let k = 1; k <= steps; k++) {
        const s = k / steps, u = 1 - s;
        push(u * u * x0 + 2 * u * s * x1 + s * s * x2, u * u * y0 + 2 * u * s * y1 + s * s * y2);
      }
    } else if (cmd === "C") {
      const [x0, y0, x1, y1, x2, y2, x3, y3] = [x, y, n(), n(), n(), n(), n(), n()];
      for (let k = 1; k <= steps; k++) {
        const s = k / steps, u = 1 - s;
        const [a, b, c, e] = [u * u * u, 3 * u * u * s, 3 * u * s * s, s * s * s];
        push(a * x0 + b * x1 + c * x2 + e * x3, a * y0 + b * y1 + c * y2 + e * y3);
      }
    } else if (cmd === "Z" || cmd === "z") {
      push(sx, sy);
      end();
      cmd = "";
    } else break;
  }
  end();
  return out;
}

export class TextTool implements Tool {
  id = "text";
  cursor = "text";
  style = loadStyle();
  /** Lista fontów do pola w pasku opcji. */
  fonts: FontChoice[] = [];
  private edit: Editing | null = null;
  private box: HTMLTextAreaElement | null = null;
  private layout: TextLayout | null = null;
  private lines: number[][] = [];
  private asked = 0;
  private drag: { a: Pt; b: Pt } | null = null;
  /** Zaznaczanie liter myszą: znak, od którego zaczęto. */
  private anchor: number | null = null;
  private saving = false;
  /** Trwający zapis: następna edycja zaczyna się po nim. */
  saved: Promise<void> | null = null;
  /** Trwa wczytywanie edytowanego tekstu; `at` = gdzie postawić kursor. */
  private loading: { at?: Pt; done: Promise<void>; all?: boolean; clear?: boolean } | null = null;

  constructor(private host: TextToolHost) {
    document.addEventListener("selectionchange", () => this.box && this.host.redraw());
  }

  /** Obiekt, którego litery rysuje podgląd. */
  get editing(): number | undefined {
    return this.loading || !this.edit ? undefined : this.edit.id;
  }

  /** Fokus należy do pola tekstowego: kanwa go nie zabiera. */
  get typing(): boolean {
    return this.box !== null;
  }

  // ---------- wskaźnik ----------

  down(p: SnapResult, e: PointerEvent) {
    if (this.saving) return;
    const raw = this.host.pointer(e);
    if (this.loading) {
      this.loading.at = raw;
      return;
    }
    if (this.edit) {
      const i = this.caretAt(raw);
      if (i === null) return void this.commit();
      this.anchor = i;
      this.select(i, i);
      return;
    }
    const hit = this.host.textAt(raw);
    if (hit) return void this.begin(hit.id, raw);
    this.drag = { a: [p.x, p.y], b: [p.x, p.y] };
  }

  move(p: SnapResult, e: PointerEvent, pressed: boolean) {
    if (!pressed) return;
    if (this.anchor !== null) {
      const i = this.caretAt(this.host.pointer(e), Infinity);
      if (i !== null) this.select(this.anchor, i);
    } else if (this.drag) this.drag.b = [p.x, p.y];
  }

  up(p: SnapResult) {
    this.anchor = null;
    const d = this.drag;
    this.drag = null;
    if (!d) return;
    const [w, ht] = [Math.abs(p.x - d.a[0]), Math.abs(p.y - d.a[1])];
    const min = this.host.pickTolerance();
    const frame: [number, number] | undefined = w > min && ht > min ? [w, ht] : undefined;
    this.start({ at: frame ? [Math.min(p.x, d.a[0]), Math.max(p.y, d.a[1])] : d.a, frame, was: "", back: false }, "", 0);
  }

  key(e: KeyboardEvent) {
    if (e.key !== "Escape" || !(this.edit || this.drag)) return false;
    this.drag = null;
    void this.commit();
    return true;
  }

  /** Inne narzędzie albo inna akcja: wpisany tekst nie ginie. */
  leave() {
    this.drag = null;
    if (this.edit) void this.commit(false);
  }

  onScene() {
    if (this.edit?.id !== undefined && !this.saving && !this.loading && !this.host.hasObject(this.edit.id)) this.stop();
  }

  // ---------- edycja ----------

  /** Zaczyna edycję obiektu; `at` ustawia kursor w tym miejscu. */
  async begin(id: number, at?: Pt, back = false) {
    if (this.edit || this.saving) return;
    // pole jest od razu: litery wpisane przed odpowiedzią hosta nie giną
    const edit: Editing = { id, at: [0, 0], was: "", back };
    this.start(edit, "", 0);
    const job = this.load(edit, id);
    this.loading = { at, done: job };
    await job;
  }

  private async load(edit: Editing, id: number) {
    try {
      const info = await this.host.rpc.execute<TextInfo>("text.info", { id });
      const layout = await this.host.rpc.execute<TextLayout>("text.layout", { id });
      const { at, all, clear } = this.loading ?? {};
      const box = this.box;
      this.loading = null;
      if (this.edit !== edit || !box) return;
      const typed = box.value;
      edit.was = box.value = info.text;
      this.setLayout(layout);
      const i = (at ? this.caretAt(at, Infinity) : null) ?? chars(info.text);
      this.select(i, i);
      this.host.editingChanged();
      if (clear || (all && typed)) {
        // „zaznacz wszystko” i kasowanie albo pisanie, zanim przyszła treść
        box.value = typed;
        void this.ask();
      } else if (all) this.select(0, chars(info.text));
      else if (typed) {
        box.setRangeText(typed, box.selectionStart, box.selectionEnd, "end");
        void this.ask();
      }
    } catch (e) {
      this.loading = null;
      this.host.fail(String((e as Error).message ?? e));
      if (this.edit === edit) this.stop();
    }
  }

  private start(e: Editing, text: string, caret: number, layout: TextLayout | null = null) {
    this.edit = e;
    this.setLayout(layout);
    const box = h("textarea", { class: "text-edit", "data-testid": "text-edit", "data-command": e.id === undefined ? "text.add" : "text.set", title: t("text-edit"), "aria-label": t("text-edit"), spellcheck: "false", autocomplete: "off" });
    box.value = text;
    box.addEventListener("input", () => {
      if (box.value.includes("\t")) {
        const at = box.selectionStart;
        const extra = 3 * (box.value.slice(0, at).split("\t").length - 1);
        box.value = box.value.replaceAll("\t", "    ");
        box.setSelectionRange(at + extra, at + extra);
      }
      void this.ask();
    });
    box.addEventListener("keydown", (k) => {
      k.stopPropagation();
      if (this.loading) {
        if ((k.ctrlKey || k.metaKey) && k.key.toLowerCase() === "a") this.loading.all = true;
        else if (this.loading.all && (k.key === "Delete" || k.key === "Backspace")) this.loading.clear = true;
      }
      if (k.key === "Escape" || (k.key === "Enter" && (k.ctrlKey || k.metaKey))) {
        k.preventDefault();
        void this.commit();
      }
    });
    // przełączenie okna systemu nie kończy pisania
    box.addEventListener("blur", () => this.box === box && document.hasFocus() && void this.commit());
    this.box = box;
    document.getElementById("canvas")!.parentElement!.append(box);
    box.focus({ preventScroll: true });
    this.select(caret, caret);
    this.host.editingChanged();
  }

  private stop() {
    const back = this.edit?.back;
    const box = this.box;
    this.box = this.edit = null;
    box?.remove();
    this.asked++;
    this.setLayout(null);
    this.host.editingChanged();
    if (back) this.host.back();
  }

  /** Zapisuje jako jeden krok cofania; pusty tekst usuwa obiekt. */
  async commit(back = true) {
    await this.loading?.done;
    const [e, box] = [this.edit, this.box];
    if (!e || !box || this.saving) return;
    const text = box.value;
    const caret = chars(text.slice(0, box.selectionStart));
    this.saving = true;
    let done = () => {};
    this.saved = new Promise((r) => (done = r));
    this.box = null;
    box.remove();
    if (!back) e.back = false;
    let ok = true;
    if (e.id === undefined) {
      if (text.trim()) {
        ok = !!(await this.host.run("text.add", { ...this.style, text, x: e.at[0], y: e.at[1], layer: this.host.layer, ...(e.frame ? { frame: e.frame } : {}) }));
      }
    } else if (!text.trim()) ok = (await this.host.run("object.delete", { ids: [e.id] })) !== undefined;
    else if (text !== e.was) ok = !!(await this.host.run("text.set", { id: e.id, text }));
    if (ok) await this.host.refresh().catch(() => undefined);
    this.saving = false;
    // błąd (np. brak fontu) nie może skasować wpisanego tekstu
    if (ok) this.stop();
    else this.start(e, text, caret, this.layout);
    this.saved = null;
    done();
  }

  /** Podgląd z hosta; liczy się tylko najnowsza odpowiedź. */
  private async ask() {
    const [e, box] = [this.edit, this.box];
    if (!e || !box) return;
    if (this.loading) return;
    const n = ++this.asked;
    const text = box.value;
    if (!text.trim()) {
      this.setLayout(null);
      return;
    }
    const from = e.id === undefined ? { ...this.style, x: e.at[0], y: e.at[1], ...(e.frame ? { frame: e.frame } : {}) } : { id: e.id };
    try {
      const l = await this.host.rpc.execute<TextLayout>("text.layout", { ...from, text });
      if (n === this.asked) this.setLayout(l);
    } catch (err) {
      if (n === this.asked) this.host.fail(String((err as Error).message ?? err));
    }
  }

  private setLayout(l: TextLayout | null) {
    this.layout = l;
    this.lines = l ? flatten(l.d, l.transform) : [];
    this.host.redraw();
  }

  // ---------- kursor ----------

  /** Dół i góra kursora w świecie. */
  private bar(c: Caret): [Pt, Pt] {
    const m = this.layout?.transform ?? [1, 0, 0, 1, 0, 0];
    const at = (x: number, y: number): Pt => [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]];
    return [at(c.x, c.y), at(c.x - Math.sin(c.angle) * c.height, c.y + Math.cos(c.angle) * c.height)];
  }

  /** Znak najbliższy punktowi; `null` = punkt poza tekstem. */
  private caretAt(p: Pt, reach?: number): number | null {
    let best = Infinity;
    let found: number | null = null;
    for (const c of this.layout?.carets ?? []) {
      const [a, b] = this.bar(c);
      const [dx, dy] = [b[0] - a[0], b[1] - a[1]];
      const len = dx * dx + dy * dy;
      const s = len > 0 ? Math.max(0, Math.min(1, ((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len)) : 0;
      const dist = Math.hypot(p[0] - a[0] - s * dx, p[1] - a[1] - s * dy);
      if (dist < best && dist <= (reach ?? Math.sqrt(len))) {
        best = dist;
        found = c.index;
      }
    }
    return found;
  }

  /** Zaznacza znaki `a..b` w polu (indeksy znaków, nie jednostek UTF-16). */
  private select(a: number, b: number) {
    if (!this.box) return;
    const all = [...this.box.value];
    const unit = (i: number) => all.slice(0, i).join("").length;
    const [from, to] = [unit(Math.min(a, b)), unit(Math.max(a, b))];
    this.box.setSelectionRange(from, to, a <= b ? "forward" : "backward");
    this.host.redraw();
  }

  preview(): number[][] {
    if (this.drag) {
      const { a, b } = this.drag;
      return [[a[0], a[1], b[0], a[1], b[0], b[1], a[0], b[1], a[0], a[1]]];
    }
    const e = this.edit;
    if (!e) return [];
    const out = [...this.lines];
    if (e.frame) {
      const [x, y, w, ht] = [...e.at, ...e.frame];
      out.push([x, y, x + w, y, x + w, y - ht, x, y - ht, x, y]);
    }
    const box = this.box;
    if (!box) return out;
    const carets = this.layout?.carets ?? [];
    if (!carets.length) {
      // pusty tekst: kursor stoi tam, gdzie zacznie się pisanie
      const y = e.at[1] - (e.frame ? this.style.size : 0);
      if (e.id === undefined) out.push([e.at[0], y, e.at[0], y + this.style.size]);
      return out;
    }
    const [from, to] = [chars(box.value.slice(0, box.selectionStart)), chars(box.value.slice(0, box.selectionEnd))];
    if (from === to) {
      const c = carets.find((x) => x.index === from) ?? carets[carets.length - 1];
      out.push(this.bar(c).flat());
      return out;
    }
    // zaznaczone litery: ramka między sąsiednimi kursorami jednego wiersza
    carets.forEach((c, i) => {
      const next = carets[i + 1];
      if (!next || c.index < from || next.index > to || Math.hypot(next.x - c.x, next.y - c.y) > c.height * 4) return;
      const [[a, b], [d, f]] = [this.bar(c), this.bar(next)];
      out.push([...a, ...d, ...f, ...b, ...a]);
    });
    return out;
  }

  extraNodes() {
    return [];
  }

  input() {
    return null;
  }

  /** Pasek opcji: font i rozmiar nowych tekstów. */
  options(): HTMLElement[] {
    const families = [...new Set([this.style.font, ...this.fonts.map((f) => f.family)])].sort((a, b) => a.localeCompare(b));
    const set = (s: Partial<TextStyle>) => {
      this.style = { ...this.style, ...s };
      saveStyle(this.style);
    };
    const font = h("select", { "data-testid": "opt-font", "data-command": "text.add", title: t("opt-font.title"), "aria-label": t("opt-font") }, ...families.map((f) => h("option", { value: f, selected: f === this.style.font }, f)));
    font.addEventListener("change", () => set({ font: font.value, style: this.fonts.find((f) => f.family === font.value)?.style ?? "Regular" }));
    const size = h("input", { type: "text", inputmode: "decimal", class: "cell", value: String(this.style.size), "data-testid": "opt-size", "data-command": "text.add", title: t("opt-size.title"), "aria-label": t("opt-size") });
    size.addEventListener("keydown", (e) => e.stopPropagation());
    size.addEventListener("change", () => {
      const v = parseNum(size.value);
      if (v !== null && v > 0) set({ size: v });
      size.value = String(this.style.size);
    });
    return [h("label", { class: "opt" }, t("opt-font"), font), h("label", { class: "opt" }, t("opt-size"), size, "mm")];
  }
}
