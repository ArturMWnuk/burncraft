// Okno „Tekst” (M4.4, ADR 0019): treść, font i układ zaznaczonego tekstu, tekst na ścieżce,
// wypaczenie i pisownia. Każda zmiana to polecenie `text.*`; podgląd liczy `text.layout`.

import { h, num } from "./dom";
import { fileDialog } from "./filedialog";
import { t } from "./i18n";
import type { SceneObject } from "./scene";
import type { FontChoice, TextInfo, TextLayout } from "./texttool";
import { ToolDialog, ToolDialogHost } from "./tooldialog";

const NS = "http://www.w3.org/2000/svg";
const FLAGS = ["kerning", "ligatures", "weld", "vertical"] as const;
const PRESETS = ["arc", "bulge", "wave", "flag", "cone"] as const;

type Key = "size" | "letter_spacing" | "line_spacing" | "features" | "frame_w" | "frame_h" | "offset";

interface Values extends Record<Key, string>, Record<(typeof FLAGS)[number], boolean> {
  text: string;
  font: string;
  style: string;
  align: string;
  flip: boolean;
  variable: boolean;
}

interface SpellError {
  word: string;
  start: number;
  end: number;
  suggestions: string[];
}

interface Dictionaries {
  folder: string | null;
  available: string[];
  languages: string[];
  words: string[];
}

export class TextDialog extends ToolDialog {
  private info: TextInfo | null = null;
  private v: Values = this.read(null);
  /** Pola zmienione od ostatniego zapisu. */
  private changed = new Set<keyof Values>();
  private fonts: FontChoice[] = [];
  private message = "";
  private errors: SpellError[] | null = null;
  private dict: Dictionaries | null = null;
  private preset: string = "arc";
  private amount = "50";
  private timer = 0;
  /** Komunikat w oknie pochodzi z podglądu. */
  private previewError = false;
  private asked = 0;
  private picture = document.createElementNS(NS, "svg");

  constructor(host: ToolDialogHost) {
    super(host, "txt", "textdlg", "text.close");
    this.picture.setAttribute("class", "txt-picture");
    this.picture.setAttribute("role", "img");
  }

  open() {
    this.message = "";
    this.errors = null;
    this.changed.clear();
    this.info = null;
    this.v = this.read(null);
    this.show();
    void this.load();
    return {};
  }

  close() {
    clearTimeout(this.timer);
    this.asked++;
    return super.close();
  }

  refresh() {
    if (this.root && !this.busy && !this.changed.size) void this.load(false);
  }

  /** Zaznaczony tekst, a bez zaznaczenia jedyny w projekcie. */
  private target(): SceneObject | undefined {
    const all = (this.host.scene?.objects ?? []).filter((o) => o.type === "text");
    const sel = new Set(this.host.scene?.selection ?? []);
    return all.find((o) => sel.has(o.id)) ?? (all.length === 1 ? all[0] : undefined);
  }

  /** Zaznaczony obiekt, który może być ścieżką albo kształtem dla tekstu. */
  private partner(): SceneObject | undefined {
    const sel = new Set(this.host.scene?.selection ?? []);
    return this.host.scene?.objects.find((o) => sel.has(o.id) && !["text", "image", "group"].includes(o.type));
  }

  private read(i: TextInfo | null): Values {
    const s = i?.spec;
    const r = s?.runs[0];
    const f = s?.flow;
    return {
      text: i?.text ?? "",
      font: r?.font.family ?? "Hershey Sans",
      style: r?.font.style ?? "Regular",
      size: num(r?.size ?? 10),
      kerning: r?.kerning ?? true,
      ligatures: r?.ligatures ?? true,
      features: r?.features?.join(", ") ?? "",
      align: s?.align ?? "left",
      letter_spacing: num(s?.letter_spacing ?? 0),
      line_spacing: num(s?.line_spacing ?? 1),
      vertical: s?.vertical ?? false,
      weld: s?.weld ?? false,
      frame_w: f?.kind === "frame" ? num(f.w) : "",
      frame_h: f?.kind === "frame" ? num(f.h) : "",
      offset: f?.kind === "path" ? num(f.offset) : "0",
      flip: f?.kind === "path" ? f.flip : false,
      variable: i?.variable ?? false,
    };
  }

  private async load(fonts = true) {
    const o = this.target();
    try {
      if (fonts) {
        this.fonts = (await this.host.rpc.execute<{ fonts: FontChoice[] }>("font.list")).fonts;
        this.dict = await this.host.rpc.execute<Dictionaries>("text.dictionaries").catch(() => null);
      }
      const info = o ? await this.host.rpc.execute<TextInfo>("text.info", { id: o.id }) : null;
      // pola, które użytkownik już zmienia, zostają
      if (!this.root) return;
      if (info?.text !== this.info?.text || info?.id !== this.info?.id) this.errors = null;
      this.info = info;
      if (!this.changed.size) this.v = this.read(info);
    } catch (e) {
      this.error = String((e as Error).message ?? e);
    }
    this.render();
    this.later(0);
  }

  // ---------- zmiany ----------

  private set<K extends keyof Values>(k: K, v: Values[K]) {
    this.v[k] = v;
    this.changed.add(k);
    this.later();
  }

  private area(): HTMLTextAreaElement | null {
    return this.box?.querySelector<HTMLTextAreaElement>('[data-testid="txt-text"]') ?? null;
  }

  /** Zaznaczone litery w znakach (nie jednostkach UTF-16); `null` = cały tekst. */
  private range(): [number, number] | null {
    const e = this.area();
    if (!e || e.selectionStart === e.selectionEnd) return null;
    return [e.selectionStart, e.selectionEnd].map((i) => [...e.value.slice(0, i)].length) as [number, number];
  }

  /** Parametry `text.set` tylko dla zmienionych pól. */
  private params(all = false): Record<string, unknown> {
    const o: Record<string, unknown> = {};
    const has = (k: keyof Values) => all || this.changed.has(k);
    const need = (k: Key) => {
      const n = this.number(k, this.v[k]);
      if (n === null) throw new Error(t("td-bad-number", { field: t(`txt-${k}`) }));
      return n;
    };
    for (const k of ["text", "font", "style", "align", "variable", ...FLAGS] as const) if (has(k)) o[k] = this.v[k];
    for (const k of ["size", "letter_spacing", "line_spacing"] as const) if (has(k)) o[k] = need(k);
    if (has("features")) o.features = this.v.features.split(/[\s,;]+/).filter(Boolean);
    if (has("frame_w") || has("frame_h")) {
      const empty = !this.v.frame_w.trim() && !this.v.frame_h.trim();
      if (!empty) o.frame = [need("frame_w"), need("frame_h")];
      else if (!all) o.frame = null;
    }
    const styles = ["font", "style", "size", "kerning", "ligatures", "features"].some((k) => k in o);
    const range = this.range();
    if (range && styles && !all) o.range = range;
    return o;
  }

  private async apply(): Promise<boolean> {
    this.message = "";
    const id = this.info?.id;
    const sent = new Set(this.changed);
    // zmiany wpisane w trakcie zapisu czekają na następny
    const failed = () => {
      for (const k of sent) this.changed.add(k);
      this.render();
      return false;
    };
    try {
      const path = this.info?.spec.flow.kind === "path" ? this.info.spec.flow.object : null;
      const p = this.params(id === undefined);
      const moved = path !== null && (this.changed.has("offset") || this.changed.has("flip"));
      const [offset, flip] = [this.number("offset", this.v.offset) ?? 0, this.v.flip];
      this.changed.clear();
      if (id === undefined) {
        const [w, ht] = this.host.scene?.workspace ?? [100, 100];
        const r = await this.call<{ id: number }>("text.add", { ...p, x: w / 4, y: ht / 2, layer: this.host.layer });
        if (!r) return failed();
      } else {
        if (Object.keys(p).length && !(await this.call("text.set", { id, ...p }))) return failed();
        if (moved && !(await this.call("text.on_path", { id, path_id: path, offset, flip }))) return failed();
      }
    } catch (e) {
      this.error = (e as Error).message;
      return failed();
    }
    await this.host.refresh();
    await this.load(false);
    return true;
  }

  /** Polecenie na tekście po zapisaniu wpisanych zmian. */
  private async act<T>(id: string, params: object = {}): Promise<T | undefined> {
    if (this.changed.size && !(await this.apply())) return undefined;
    const target = this.info?.id;
    if (target === undefined) return undefined;
    const r = await this.call<T>(id, { id: target, ...params });
    if (r && id !== "text.spell") {
      await this.host.refresh();
      await this.load(false);
    }
    this.render();
    return r;
  }

  // ---------- podgląd ----------

  private later(ms = 150) {
    clearTimeout(this.timer);
    this.timer = window.setTimeout(() => void this.preview(), ms);
  }

  private async preview() {
    const n = ++this.asked;
    if (!this.root) return;
    let l: TextLayout | null = null;
    try {
      const id = this.info?.id;
      if (this.v.text.trim() && !this.info?.missing_fonts.length) {
        l = await this.host.rpc.execute<TextLayout>("text.layout", id === undefined ? this.params(true) : { id, ...this.params() });
      }
      if (n === this.asked && this.previewError) this.put("txt-error", "");
      if (n === this.asked) this.previewError = false;
    } catch (e) {
      if (n === this.asked) {
        this.put("txt-error", String((e as Error).message ?? e));
        this.previewError = true;
      }
    }
    if (n !== this.asked) return;
    const g = document.createElementNS(NS, "g");
    g.setAttribute("transform", "scale(1,-1)");
    const path = document.createElementNS(NS, "path");
    path.setAttribute("d", l?.d ?? "");
    g.append(path);
    this.picture.replaceChildren(g);
    const b = path.getBBox();
    const pad = Math.max(b.width, b.height, 1) * 0.04;
    this.picture.setAttribute("viewBox", [b.x - pad, -b.y - b.height - pad, b.width + 2 * pad, b.height + 2 * pad].join(" "));
    this.put("txt-notes", [l?.overflow ? t("txt-overflow") : "", l?.missing.length ? t("txt-no-glyph", { chars: l.missing.join(" ") }) : ""].filter(Boolean).join(" "));
  }

  private put(id: string, text: string) {
    const e = this.box?.querySelector(`[data-testid="${id}"]`);
    if (e) e.textContent = text;
  }

  // ---------- pisownia ----------

  private async spell() {
    this.message = "";
    const r = await this.act<{ errors: SpellError[] }>("text.spell");
    this.errors = r?.errors ?? null;
    if (r && !r.errors.length) this.message = t("txt-spell-ok");
    this.render();
  }

  private async fix(e: SpellError, word: string) {
    const c = [...this.v.text];
    this.set("text", [...c.slice(0, e.start), ...word, ...c.slice(e.end)].join(""));
    await this.spell();
  }

  private async dictionaries(params: object) {
    const r = await this.call<Dictionaries>("text.dictionaries", params);
    if (r) this.dict = r;
    this.render();
    return r;
  }

  private async pickDictionaries() {
    const folder = await fileDialog(this.host, { title: t("txt-dict"), action: t("txt-dict-do"), save: false, folder: true, command: "text.dictionaries", types: [{ label: "Hunspell (.dic)", ext: ["dic"] }] });
    if (!this.root) return;
    this.host.modal = true;
    if (folder) await this.dictionaries({ folder });
  }

  // ---------- widok ----------

  protected render() {
    const e = this.area();
    const sel = e ? ([e.selectionStart, e.selectionEnd, e.scrollTop] as const) : null;
    super.render();
    const n = this.area();
    if (n && sel) {
      n.setSelectionRange(sel[0], sel[1]);
      n.scrollTop = sel[2];
    }
  }

  private spelling(): Node[] {
    const d = this.dict;
    return [
      h("div", { class: "row wrap" },
        this.button("spell", "text.spell", () => void this.spell(), { disabled: !this.info }),
        this.button("dict", "text.dictionaries", () => void this.pickDictionaries())),
      h("p", { class: "muted" }, d?.folder ? t("txt-dict-folder", { folder: d.folder }) : t("txt-dict-none")),
      ...(d && d.available.length > 1 ? [h("div", { class: "row wrap" }, ...d.available.map((l) => {
        const box = h("input", { type: "checkbox", "data-testid": `txt-lang-${l}`, "data-command": "text.dictionaries", title: t("txt-lang", { lang: l }), checked: d.languages.includes(l) });
        box.addEventListener("change", () => void this.dictionaries({ languages: box.checked ? [...d.languages, l] : d.languages.filter((x) => x !== l) }));
        return h("label", { class: "td-check" }, box, l);
      }))] : []),
      h("ul", { class: "txt-errors" }, ...(this.errors ?? []).map((e, i) => {
        const b = (label: string, title: string, command: string, onclick: () => void) => h("button", { type: "button", "data-testid": `txt-spell-${i}-${label}`, "data-command": command, title, disabled: this.busy, onclick }, label);
        return h("li", { "data-testid": `txt-spell-${i}` }, h("strong", {}, e.word), " ",
          ...e.suggestions.slice(0, 5).map((s) => b(s, t("txt-suggest", { word: s }), "text.set", () => void this.fix(e, s))),
          b(t("txt-learn"), t("txt-learn-title", { word: e.word }), "text.dictionaries", () => void this.dictionaries({ add_word: e.word }).then((r) => r && this.spell())));
      })),
    ];
  }

  protected view(): (Node | string)[] {
    const v = this.v;
    const flow = this.info?.spec.flow;
    const partner = this.partner();
    const field = (k: Key, unit?: string) => this.text(k, "text.set", v[k], (x) => this.set(k, x), { decimal: k !== "features", unit });
    const flag = (k: (typeof FLAGS)[number]) => this.check(k, "text.set", v[k], (x) => this.set(k, x));
    const families = [...new Set([v.font, ...this.fonts.map((f) => f.family)])].sort((a, b) => a.localeCompare(b));
    const styles = [...new Set([...this.fonts.filter((f) => f.family === v.font).map((f) => f.style), v.style])];
    const area = h("textarea", { "data-testid": "txt-text", "data-command": "text.set", title: t("txt-text.title"), "aria-label": t("txt-text"), rows: 4, spellcheck: "false" });
    area.value = v.text;
    area.addEventListener("input", () => this.set("text", area.value));
    const missing = this.info?.missing_fonts ?? [];
    return [
      h("div", { class: "img-body" },
        h("div", { class: "img-side", "data-scroll": "txt-side" },
          h("fieldset", { class: "td-group" }, h("legend", {}, t("txt-group-text")),
            area,
            missing.length ? h("p", { class: "error", "data-testid": "txt-missing" }, t("txt-missing", { fonts: missing.join(", ") })) : null,
            this.check("variable", "text.set", v.variable, (x) => this.set("variable", x)),
            h("p", { class: "muted" }, t("txt-range-help")),
            this.select("font", "text.set", v.font, families.map((f) => ({ value: f, label: f })), (x) => {
              this.set("font", x);
              const have = this.fonts.filter((f) => f.family === x).map((f) => f.style);
              if (!have.includes(v.style)) this.set("style", have[0] ?? "Regular");
              this.render();
            }),
            this.select("style", "text.set", v.style, styles.map((s) => ({ value: s, label: s })), (x) => this.set("style", x)),
            field("size", "mm")),
          h("fieldset", { class: "td-group" }, h("legend", {}, t("txt-group-layout")),
            this.select("align", "text.set", v.align, ["left", "center", "right", "justify"], (x) => this.set("align", x)),
            field("letter_spacing", "mm"), field("line_spacing", "×"), field("frame_w", "mm"), field("frame_h", "mm"),
            flag("vertical"), flag("weld"), flag("kerning"), flag("ligatures"), field("features")),
          h("fieldset", { class: "td-group" }, h("legend", {}, t("txt-group-path")),
            ...(flow?.kind === "path" ? [field("offset", "mm"), this.check("flip", "text.on_path", v.flip, (x) => this.set("flip", x))] : [h("p", { class: "muted" }, t("txt-path-help"))]),
            h("div", { class: "row wrap" },
              this.button("on-path", "text.on_path", () => void this.act("text.on_path", { path_id: partner!.id }), { disabled: !this.info || !partner }),
              this.button("detach", "text.on_path", () => void this.act("text.on_path", { path_id: null }), { disabled: flow?.kind !== "path" }))),
          h("fieldset", { class: "td-group" }, h("legend", {}, t("txt-group-warp")),
            this.select("preset", "text.warp", this.preset, [...PRESETS], (x) => (this.preset = x)),
            this.text("amount", "text.warp", this.amount, (x) => (this.amount = x), { decimal: true, unit: "%" }),
            h("div", { class: "row wrap" },
              this.button("warp", "text.warp", () => void this.act("text.warp", { preset: this.preset, amount: Number(this.amount.replace(",", ".")) }), { disabled: !this.info }),
              this.button("warp-shape", "text.warp", () => void this.act("text.warp", { shape_id: partner!.id }), { disabled: !this.info || !partner }),
              this.button("warp-off", "text.warp", () => void this.act("text.warp", { shape_id: null }), { disabled: !this.info?.spec.warp }))),
          h("fieldset", { class: "td-group" }, h("legend", {}, t("txt-group-spell")), ...this.spelling())),
        h("div", { class: "img-preview" },
          this.picture,
          h("p", { class: "muted", "data-testid": "txt-notes" }),
          h("p", { class: "muted" }, this.info ? t("txt-lines-count", { n: this.info.lines }) : t("txt-new")))),
      this.errorLine(),
      h("p", { class: "img-message", role: "status", "data-testid": "txt-message" }, this.message),
      h("div", { class: "row" },
        this.button("lines", "text.lines", () => void this.act("text.lines"), { disabled: !this.info || this.info.lines < 2 }),
        h("span", { class: "grow" }),
        this.button("apply", this.info ? "text.set" : "text.add", () => void this.apply(), { cls: "primary", key: this.info ? "apply" : "add" }),
        this.button("close", "text.close", () => this.host.exec("text.close"))),
    ];
  }
}
