// Menedżer fontów (REQ-03-050, REQ-05-006…011): próbki, wyszukiwanie, ulubione, kategorie,
// ukrywanie, foldery użytkownika i osadzanie fontów w projekcie.

import { h } from "./dom";
import { fileDialog } from "./filedialog";
import { t } from "./i18n";
import { ToolDialog, ToolDialogHost } from "./tooldialog";

const NS = "http://www.w3.org/2000/svg";
/** Ile rodzin rysować naraz. */
const PAGE = 40;

interface Font {
  family: string;
  style: string;
  kind: "outline" | "stroke";
  source: "user" | "embedded" | "system" | "builtin";
  favorite: boolean;
  hidden: boolean;
  categories: string[];
}

interface FontList {
  fonts: Font[];
  categories: string[];
  recent: string[];
}

interface Folders {
  folders: string[];
  problems: { path: string; error: string }[];
}

export interface FontManagerHost extends ToolDialogHost {
  /** Użyj fontu: w zaznaczonym tekście i w nowych tekstach. */
  useFont(family: string, style: string): Promise<boolean>;
}

export class FontManager extends ToolDialog {
  private fonts: Font[] = [];
  private categories: string[] = [];
  private recent: string[] = [];
  private folders: Folders = { folders: [], problems: [] };
  private query = "";
  private filter = "all";
  private selected = "";
  private sampleText = "";
  private limit = PAGE;
  private message = "";
  /** Kontury próbek: rodzina i tekst → ścieżka. */
  private samples = new Map<string, { d: string; width: number }>();
  private timer = 0;
  /** Numer przebiegu rysowania próbek: nowa lista przerywa poprzednią. */
  private pass = 0;

  constructor(protected host: FontManagerHost) {
    super(host, "fnt", "fontmgr", "font.close");
  }

  open() {
    this.message = "";
    this.limit = PAGE;
    this.samples.clear();
    this.show();
    void this.load();
    return {};
  }

  close() {
    clearTimeout(this.timer);
    return super.close();
  }

  private async load() {
    try {
      const x = this.host.rpc;
      const [a, b, f] = [await x.execute<FontList>("font.list"), await x.execute<FontList>("font.list", { hidden: true }), await x.execute<Folders>("font.folders")];
      this.fonts = [...a.fonts, ...b.fonts];
      this.categories = a.categories;
      this.recent = a.recent;
      this.folders = f;
    } catch (e) {
      this.error = String((e as Error).message ?? e);
    }
    this.render();
  }

  /** Rodziny na liście: styl Regular (albo pierwszy) reprezentuje całą rodzinę. */
  private families(): Font[] {
    const words = this.query.toLowerCase().split(/\s+/).filter(Boolean);
    const cat = this.filter.startsWith("c:") ? this.filter.slice(2) : null;
    const seen = new Map<string, Font>();
    for (const f of this.fonts) {
      const name = `${f.family} ${f.style}`.toLowerCase();
      const ok = words.every((w) => name.includes(w)) && f.hidden === (this.filter === "hidden")
        && (this.filter !== "favorites" || f.favorite) && (this.filter !== "stroke" || f.kind === "stroke")
        && (this.filter !== "recent" || this.recent.includes(f.family)) && (cat === null || f.categories.includes(cat));
      if (ok && !seen.has(f.family)) seen.set(f.family, f);
    }
    const l = [...seen.values()];
    return this.filter === "recent" ? l.sort((a, b) => this.recent.indexOf(a.family) - this.recent.indexOf(b.family)) : l;
  }

  private async mark(family: string, change: object) {
    if (await this.call("font.mark", { family, ...change }, false)) await this.load();
    else this.render();
  }

  private async folder(params: object) {
    const r = await this.call<Folders>("font.folders", params);
    if (r) await this.load();
    else this.render();
  }

  private async addFolder() {
    const add = await fileDialog(this.host, { title: t("fnt-folder-add"), action: t("fnt-folder-do"), save: false, folder: true, command: "font.folders", types: [{ label: "TTF, OTF, SHX, SVG", ext: ["ttf", "otf", "ttc", "shx", "svg"] }] });
    if (!this.root) return;
    this.host.modal = true;
    if (add) await this.folder({ add });
  }

  private async embed(on: boolean) {
    this.message = "";
    const r = await this.call<{ embedded: string[]; refused: string[] }>("font.embed", { on });
    if (r) {
      this.message = !on ? t("fnt-embed-removed") : [r.embedded.length ? t("fnt-embedded", { fonts: r.embedded.join(", ") }) : t("fnt-embed-nothing"), ...r.refused].join(" ");
      await this.host.refresh();
    }
    this.render();
  }

  private async use(f: Font) {
    this.message = "";
    if (await this.host.useFont(f.family, f.style)) this.message = t("fnt-used", { font: f.family });
    this.render();
  }

  // ---------- próbki ----------

  private key(f: Font) {
    return `${f.family}\n${this.sampleText}`;
  }

  private draw(svg: SVGSVGElement, s: { d: string; width: number }) {
    svg.setAttribute("viewBox", `-1 -14 ${Math.max(s.width, 90) + 2} 19`);
    svg.querySelector("path")!.setAttribute("d", s.d);
  }

  /** Dorysowuje brakujące próbki porcjami, bez przebudowy listy. */
  private async loadSamples() {
    const todo = this.families().slice(0, this.limit).filter((f) => !this.samples.has(this.key(f)));
    const text = this.sampleText;
    const pass = ++this.pass;
    for (let i = 0; i < todo.length && this.root && pass === this.pass; i += 10) {
      const part = todo.slice(i, i + 10);
      try {
        const r = await this.host.rpc.execute<{ samples: { d: string; width: number }[] }>("font.sample", { fonts: part.map((f) => ({ family: f.family, style: f.style })), ...(text.trim() ? { text } : {}) });
        part.forEach((f, k) => {
          this.samples.set(`${f.family}\n${text}`, r.samples[k]);
          const svg = this.box?.querySelector<SVGSVGElement>(`[data-testid="fnt-row-${CSS.escape(f.family)}"] svg`);
          if (svg && text === this.sampleText) this.draw(svg, r.samples[k]);
        });
      } catch {
        return; // lista działa bez próbek
      }
    }
  }

  // ---------- widok ----------

  protected render() {
    super.render();
    if (this.root) void this.loadSamples();
  }

  private row(f: Font): HTMLElement {
    const svg = document.createElementNS(NS, "svg") as SVGSVGElement;
    svg.setAttribute("class", f.kind === "stroke" ? "fnt-sample stroke" : "fnt-sample");
    svg.setAttribute("preserveAspectRatio", "xMinYMid meet");
    svg.setAttribute("aria-hidden", "true");
    const path = document.createElementNS(NS, "path");
    path.setAttribute("transform", "scale(1,-1)");
    svg.append(path);
    const s = this.samples.get(this.key(f));
    if (s) this.draw(svg, s);
    const b = (id: string, label: string, title: string, pressed: boolean, change: object) =>
      h("button", { type: "button", "data-testid": `fnt-${id}-${f.family}`, "data-command": "font.mark", title, "aria-label": `${title}: ${f.family}`, "aria-pressed": String(pressed), onclick: (e: Event) => {
        e.stopPropagation();
        void this.mark(f.family, change);
      } }, label);
    return h("li", { class: "fnt-row", "data-testid": `fnt-row-${f.family}`, "aria-current": String(this.selected === f.family), tabindex: 0,
      onclick: () => this.pick(f.family),
      onkeydown: (e: KeyboardEvent) => e.key === "Enter" && e.target === e.currentTarget && this.pick(f.family) },
      h("span", { class: "fnt-name" }, h("strong", {}, f.family), h("span", { class: "muted" }, t(`fnt-kind-${f.kind}`))),
      svg as unknown as HTMLElement,
      b("favorite", f.favorite ? "★" : "☆", t(f.favorite ? "fnt-unfavorite" : "fnt-favorite"), f.favorite, { favorite: !f.favorite }),
      b("hide", t(f.hidden ? "fnt-show" : "fnt-hide"), t(f.hidden ? "fnt-show.title" : "fnt-hide.title"), f.hidden, { hidden: !f.hidden }));
  }

  private pick(family: string) {
    this.selected = family;
    this.render();
  }

  private details(): (Node | null)[] {
    const all = this.fonts.filter((f) => f.family === this.selected);
    if (!all.length) return [h("p", { class: "muted" }, t("fnt-pick"))];
    const f = all[0];
    const cats = h("input", { type: "text", "data-testid": "fnt-categories", "data-command": "font.mark", title: t("fnt-categories.title"), "aria-label": t("fnt-categories"), value: f.categories.join(", "), autocomplete: "off" });
    const save = () => {
      const categories = cats.value.split(",").map((c) => c.trim()).filter(Boolean);
      if (categories.join("\n") !== f.categories.join("\n")) void this.mark(f.family, { categories });
    };
    cats.addEventListener("change", save);
    cats.addEventListener("keydown", (e) => e.key === "Enter" && save());
    return [
      h("p", {}, h("strong", {}, f.family)),
      h("p", { class: "muted" }, t("fnt-styles", { styles: all.map((x) => x.style).join(", ") })),
      h("p", { class: "muted" }, t(`fnt-source-${f.source}`)),
      h("label", { class: "td-field" }, h("span", {}, t("fnt-categories")), h("span", { class: "td-input" }, cats)),
      h("div", { class: "row" }, this.button("use", "text.set", () => void this.use(f), { cls: "primary" })),
    ];
  }

  protected view(): (Node | string)[] {
    const list = this.families();
    if (this.filter.startsWith("c:") && !this.categories.includes(this.filter.slice(2))) this.filter = "all";
    const search = (id: "query" | "sample", value: string, set: (v: string) => void) => this.text(id, id === "query" ? "font.list" : "font.sample", value, (v) => {
      set(v);
      clearTimeout(this.timer);
      this.timer = window.setTimeout(() => {
        this.limit = PAGE;
        this.render();
      }, 150);
    });
    return [
      h("div", { class: "row wrap fnt-top" },
        search("query", this.query, (v) => (this.query = v)),
        this.select("filter", "font.list", this.filter, [
          ...["all", "favorites", "recent", "stroke", "hidden"].map((v) => ({ value: v, label: t(`fnt-filter-${v}`) })),
          ...this.categories.map((c) => ({ value: `c:${c}`, label: c })),
        ], (v) => {
          this.filter = v;
          this.limit = PAGE;
          this.render();
        }),
        search("sample", this.sampleText, (v) => (this.sampleText = v))),
      h("div", { class: "fnt-body" },
        h("div", { class: "fnt-list", "data-scroll": "fnt-list" },
          h("ul", {}, ...list.slice(0, this.limit).map((f) => this.row(f))),
          list.length ? null : h("p", { class: "muted" }, t("fnt-none")),
          list.length > this.limit ? this.button("more", "font.list", () => {
            this.limit += PAGE;
            this.render();
          }) : null),
        h("div", { class: "fnt-side", "data-scroll": "fnt-side" },
          h("fieldset", { class: "td-group" }, h("legend", {}, t("fnt-group-font")), ...this.details()),
          h("fieldset", { class: "td-group" }, h("legend", {}, t("fnt-group-folders")),
            ...this.folders.folders.map((d, i) => h("div", { class: "row" }, h("span", { class: "fnt-path", title: d }, d), this.button(`folder-remove-${i}`, "font.folders", () => void this.folder({ remove: d }), { key: "folder-remove" }))),
            ...this.folders.problems.slice(0, 5).map((p) => h("p", { class: "error" }, `${p.path.replace(/^.*[\\/]/, "")}: ${p.error}`)),
            h("div", { class: "row" }, this.button("folder-add", "font.folders", () => void this.addFolder()))),
          h("fieldset", { class: "td-group" }, h("legend", {}, t("fnt-group-embed")),
            h("p", { class: "muted" }, t("fnt-embed-help")),
            h("div", { class: "row wrap" }, this.button("embed", "font.embed", () => void this.embed(true)), this.button("embed-off", "font.embed", () => void this.embed(false)))))),
      this.errorLine(),
      h("p", { class: "img-message", role: "status", "data-testid": "fnt-message" }, this.message),
      h("div", { class: "row" }, h("span", { class: "muted" }, t("fnt-count", { n: list.length })), h("span", { class: "grow" }), this.button("close", "font.close", () => this.host.exec("font.close"))),
    ];
  }
}
