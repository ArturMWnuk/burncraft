// Okno „Płytka PCB” (REQ-11-042): z plików Gerber i Excellon robi negatyw miedzi do
// wypalania farby na laminacie (polecenie pcb.etch_mask). Okno otwiera i zamyka
// polecenie pcb.open / pcb.close; import pliku Gerber też trafia tutaj.

import { h, num, parseNum } from "./dom";
import { fileDialog, FileType } from "./filedialog";
import { getLang, t } from "./i18n";
import { Rpc } from "./rpc";

export interface PcbHost {
  rpc: Rpc;
  modal: boolean;
  /** Id wykonanych poleceń (diagnostyka, testy REQ-01-029). */
  commandLog: string[];
  exec(id: string, params?: unknown): unknown;
  refresh(): Promise<void>;
}

interface PcbResult {
  layer: number;
  mirrored: boolean;
  width: number;
  height: number;
  burn_area: number;
  min_gap: number | null;
  gap_count: number;
  holes: number;
  warnings: { code: string; message: string }[];
}

/** Rozszerzenia plików Gerber (import otwiera to okno) i wierceń. */
export const GERBER_EXT = ["gbr", "ger", "gbx", "gtl", "gbl", "gko", "gm1", "gml", "gts", "gbs", "gto", "gbo", "gtp", "gbp"];
export const DRILL_EXT = ["drl", "xln", "xnc", "exc", "drd"];

const OUTLINE = /edge[._ -]?cuts|outline|profile|\.(gko|gm1|gml)$/i;
const DRILLS = /\.(drl|xln|xnc|exc|drd)$/i;
const KEY = "bc.pcb";
const COMMAND = "pcb.etch_mask";
/** Ostrzeżenia z tłumaczeniem; pozostałe (uwagi z plików) pokazuje tekst polecenia. */
const WARNINGS = ["gap_too_small", "interval_too_wide", "copper_outside_board", "outside_workspace", "side_unknown", "not_copper"];

const DEFAULTS = { beam: "0.1", clearance: "0", interval: "", margin: "2", band: "1", mark: "0.4", x: "10", y: "10", area: "full" };
type Options = typeof DEFAULTS;

const splitPath = (p: string) => {
  const i = Math.max(p.lastIndexOf("/"), p.lastIndexOf("\\"));
  return { dir: p.slice(0, i + 1), name: p.slice(i + 1) };
};

function common(a: string, b: string): number {
  let i = 0;
  while (i < a.length && a[i].toLowerCase() === b[i]?.toLowerCase()) i++;
  return i;
}

/** Liczba w języku okna. */
const show = (v: number) => (getLang() === "pl" ? num(v).replace(".", ",") : num(v));

export class PcbDialog {
  private root: HTMLElement | null = null;
  private box: HTMLElement | null = null;
  private files = { copper: "", outline: "", drills: "" };
  /** Pola wypełnione automatycznie: zmiana pliku miedzi może je podmienić. */
  private auto = { outline: true, drills: true };
  private side = "auto";
  private opts: Options = { ...DEFAULTS };
  private result: PcbResult | null = null;
  private error = "";
  private busy = false;
  private search = 0;
  /** Trwające szukanie obrysu i wierceń: przygotowanie na nie czeka. */
  private searching: Promise<void> = Promise.resolve();

  constructor(private host: PcbHost) {
    try {
      const saved = JSON.parse(localStorage.getItem(KEY) ?? "{}");
      for (const k of Object.keys(DEFAULTS) as (keyof Options)[]) if (typeof saved[k] === "string") this.opts[k] = saved[k];
    } catch {
      // bez pamięci przeglądarki
    }
  }

  open(p: { path?: string } = {}) {
    this.host.modal = true;
    this.result = null;
    this.error = "";
    if (!this.root) {
      this.box = h("div", { class: "dialog pcb", role: "dialog", "aria-modal": "true", tabindex: -1 });
      this.root = h("div", { class: "dialog-backdrop", "data-testid": "pcb-dialog" }, this.box);
      this.root.addEventListener("keydown", (e: KeyboardEvent) => {
        e.stopPropagation();
        if (e.key === "Escape") this.host.exec("pcb.close");
      });
      document.body.append(this.root);
    }
    if (p.path) this.setCopper(p.path);
    this.render();
    this.box?.focus({ preventScroll: true });
    return {};
  }

  close() {
    if (!this.root) return {};
    this.root.remove();
    this.root = this.box = null;
    this.host.modal = false;
    return {};
  }

  retranslate() {
    if (this.root) this.render();
  }

  // ---------- pliki ----------

  private setCopper(path: string) {
    if (path === this.files.copper) return;
    this.files.copper = path;
    for (const k of ["outline", "drills"] as const) {
      if (!this.files[k]) this.auto[k] = true;
      if (this.auto[k]) this.files[k] = "";
    }
    this.searching = this.findSiblings(path);
    this.sync();
  }

  /** Obrys i wiercenia tej samej płytki z folderu pliku miedzi. */
  private async findSiblings(path: string) {
    const mine = ++this.search;
    const { dir, name } = splitPath(path);
    try {
      const l = await this.host.rpc.call<{ entries: { name: string; path: string; dir: boolean }[] }>("gui.browse", { dir: dir || ".", ext: [] });
      if (mine !== this.search) return;
      const best = (re: RegExp) => {
        const found = l.entries.filter((e) => !e.dir && re.test(e.name) && e.name !== name).map((e) => ({ path: e.path, n: common(e.name, name) }));
        const n = Math.max(0, ...found.map((f) => f.n));
        // pliki innej płytki w tym samym folderze mają inny początek nazwy
        return found.filter((f) => f.n === n && (n > 0 || found.length === 1)).map((f) => f.path);
      };
      if (this.auto.outline) this.files.outline = best(OUTLINE)[0] ?? "";
      if (this.auto.drills) this.files.drills = best(DRILLS).join("; ");
    } catch {
      return; // nieistniejący folder: błąd pokaże dopiero przygotowanie
    }
    this.sync();
  }

  private async browse(field: "copper" | "outline" | "drills") {
    const type = (key: string, ext: string[]): FileType => ({ label: ext.length ? `${t(key)} (${ext.slice(0, 5).map((x) => `.${x}`).join(", ")}…)` : t(key), ext });
    const all = type("pcb-type-all", []);
    const path = await fileDialog(this.host, {
      title: t(`pcb-${field}`), action: t("pcb-choose"), save: false, command: COMMAND,
      types: field === "drills" ? [type("pcb-type-drill", [...DRILL_EXT, "gbr"]), all] : [type("pcb-type-gerber", GERBER_EXT), all],
    });
    if (!this.root) return;
    this.host.modal = true;
    if (path) {
      if (field === "copper") this.setCopper(path);
      else {
        this.auto[field] = false;
        this.files[field] = field === "drills" && this.files.drills ? `${this.files.drills}; ${path}` : path;
      }
    }
    this.render();
    this.box?.focus({ preventScroll: true });
  }

  // ---------- polecenia ----------

  private async run() {
    if (this.busy) return;
    await this.searching;
    if (this.busy || !this.root) return;
    const value = (k: keyof Options) => parseNum(this.opts[k].trim() || "x");
    const at = [value("x"), value("y")];
    const band = this.opts.area === "band";
    const params = {
      copper: this.files.copper.trim(),
      outline: this.files.outline.trim() || null,
      drills: this.files.drills.split(";").map((s) => s.trim()).filter(Boolean),
      side: this.side,
      beam_width: value("beam"),
      copper_margin: value("clearance"),
      interval: this.opts.interval.trim() ? value("interval") : null,
      margin: value("margin"),
      band: band ? value("band") : null,
      drill_mark: value("mark"),
      at,
    };
    const bad = [params.beam_width, params.copper_margin, params.margin, params.drill_mark, ...at].includes(null)
      || (band && params.band === null) || (!!this.opts.interval.trim() && params.interval === null);
    this.result = null;
    this.error = bad ? t("pcb-bad-number") : "";
    if (bad) return this.render();
    try {
      localStorage.setItem(KEY, JSON.stringify(this.opts));
    } catch {
      // tylko wygoda
    }
    this.busy = true;
    this.render();
    try {
      this.host.commandLog.push(COMMAND);
      this.result = await this.host.rpc.execute<PcbResult>(COMMAND, params);
      await this.host.refresh();
    } catch (e) {
      this.error = String((e as Error).message ?? e);
    } finally {
      this.busy = false;
    }
    this.render();
  }

  /** Zwykły import: kształty miedzi jako rysunek. */
  private async importOnly() {
    if (this.busy) return;
    this.busy = true;
    this.error = "";
    this.render();
    try {
      this.host.commandLog.push("file.import");
      await this.host.rpc.execute("file.import", { path: this.files.copper.trim() });
      await this.host.refresh();
      this.host.exec("pcb.close");
      // pliki Gerber mają własny układ współrzędnych, zwykle poza stroną
      this.host.exec("view.zoom_selection");
    } catch (e) {
      this.error = String((e as Error).message ?? e);
    } finally {
      this.busy = false;
    }
    this.render();
  }

  private leave(id: string, params: unknown) {
    this.host.exec("pcb.close");
    this.host.exec(id, params);
  }

  // ---------- widok ----------

  private button(id: string, command: string, key: string, onclick: () => void, o: { cls?: string; disabled?: boolean } = {}) {
    return h("button", { class: o.cls ?? "", "data-testid": `pcb-${id}`, "data-command": command, title: t(`${key}.title`), disabled: this.busy || o.disabled, onclick }, t(key));
  }

  private fileRow(field: "copper" | "outline" | "drills") {
    const input = h("input", { type: "text", "data-testid": `pcb-${field}`, "data-command": COMMAND, title: t(`pcb-${field}.title`), value: this.files[field], placeholder: t(`pcb-${field}-empty`), spellcheck: "false", autocomplete: "off" });
    input.addEventListener("input", () => {
      if (field === "copper") {
        // dopisanie obrysu i otworów dopiero po wpisaniu całej ścieżki (change)
        for (const id of ["run", "import-only"]) this.el(id)?.toggleAttribute("disabled", !input.value.trim());
        return;
      }
      this.auto[field] = false;
      this.files[field] = input.value;
      this.sync();
    });
    if (field === "copper") input.addEventListener("change", () => this.setCopper(input.value));
    return h("div", { class: "pcb-file" },
      h("label", {}, h("span", {}, t(`pcb-${field}`)), input),
      h("button", { "data-testid": `pcb-${field}-browse`, "data-command": COMMAND, title: t("pcb-browse.title"), "aria-label": `${t(`pcb-${field}`)}: ${t("pcb-browse")}`, disabled: this.busy, onclick: () => void this.browse(field) }, t("pcb-browse")));
  }

  private number(id: string, key: keyof Options, o: { disabled?: boolean; placeholder?: string } = {}) {
    const input = h("input", { type: "text", inputmode: "decimal", "data-testid": `pcb-${id}`, "data-command": COMMAND, title: t(`pcb-${id}.title`), value: this.opts[key], placeholder: o.placeholder, disabled: o.disabled, autocomplete: "off" });
    input.addEventListener("input", () => (this.opts[key] = input.value));
    return h("label", { class: "pcb-num" }, h("span", {}, t(`pcb-${id}`)), input, h("span", { class: "unit" }, "mm"));
  }

  private select(id: string, value: string, options: string[], onchange: (v: string) => void) {
    const s = h("select", { "data-testid": `pcb-${id}`, "data-command": COMMAND, title: t(`pcb-${id}.title`) },
      ...options.map((o) => h("option", { value: o, selected: o === value }, t(`pcb-${id}-${o}`))));
    s.addEventListener("change", () => onchange(s.value));
    return h("label", { class: "pcb-num" }, h("span", {}, t(`pcb-${id}`)), s);
  }

  private el(id: string) {
    return this.box?.querySelector<HTMLInputElement>(`[data-testid="pcb-${id}"]`) ?? null;
  }

  /** Pliki i blokady pól bez przebudowy okna: przebudowa między wciśnięciem a puszczeniem
   *  przycisku myszy zgubiłaby kliknięcie. */
  private sync() {
    for (const k of ["copper", "outline", "drills"] as const) {
      const input = this.el(k);
      if (input && input.value !== this.files[k]) input.value = this.files[k];
    }
    const off: Record<string, boolean> = {
      run: this.busy || !this.files.copper.trim(),
      "import-only": this.busy || !this.files.copper.trim(),
      mark: !this.files.drills.trim(),
      margin: !!this.files.outline.trim(),
    };
    for (const [id, v] of Object.entries(off)) this.el(id)?.toggleAttribute("disabled", v);
    // wynik dotyczy poprzednich plików
    this.box?.querySelector(".pcb-report")?.classList.add("stale");
  }

  private render() {
    if (!this.box) return;
    // przerysowanie nie zabiera fokusu z pola, w którym użytkownik pisze
    const active = this.box.contains(document.activeElement) ? (document.activeElement as HTMLElement).dataset.testid : undefined;
    const ready = !!this.files.copper.trim();
    const run = this.button("run", COMMAND, this.busy ? "pcb-busy" : "pcb-run", () => void this.run(), { cls: "primary", disabled: !ready });
    const only = this.button("import-only", "file.import", "pcb-import-only", () => void this.importOnly(), { disabled: !ready });
    this.box.setAttribute("aria-label", t("pcb-title"));
    this.box.replaceChildren(
      h("h2", {}, t("pcb-title")),
      h("p", { class: "muted" }, t("pcb-intro")),
      this.fileRow("copper"), this.fileRow("outline"), this.fileRow("drills"),
      h("div", { class: "pcb-grid" },
        this.select("side", this.side, ["auto", "top", "bottom"], (v) => (this.side = v)),
        this.number("beam", "beam"),
        this.select("area", this.opts.area, ["full", "band"], (v) => {
          this.opts.area = v;
          this.render();
        }),
        this.number("band", "band", { disabled: this.opts.area !== "band" }),
        this.number("clearance", "clearance"),
        this.number("interval", "interval", { placeholder: t("pcb-interval-auto") }),
        this.number("mark", "mark", { disabled: !this.files.drills.trim() }),
        this.number("margin", "margin", { disabled: !!this.files.outline.trim() }),
        this.number("x", "x"), this.number("y", "y")),
      h("p", { class: "error", role: "alert", "data-testid": "pcb-error" }, this.error),
      ...this.report(),
      h("div", { class: "row pcb-actions" },
        only,
        h("span", { class: "grow" }),
        this.button("close", "pcb.close", "pcb-close", () => this.host.exec("pcb.close")),
        run));
    if (active) this.box.querySelector<HTMLElement>(`[data-testid="${active}"]`)?.focus({ preventScroll: true });
    if (this.box.contains(document.activeElement) === false && active) this.box.focus({ preventScroll: true });
  }

  private warning(r: PcbResult, w: { code: string; message: string }): string {
    if (!WARNINGS.includes(w.code)) return w.message;
    return t(`pcb-warn-${w.code.replaceAll("_", "-")}`, { count: r.gap_count, gap: show(r.min_gap ?? 0) });
  }

  private report(): HTMLElement[] {
    const r = this.result;
    if (!r) return [];
    const parts = [
      t("pcb-summary", { w: show(r.width), h: show(r.height), area: show(Math.round(r.burn_area / 10) / 10), holes: r.holes }),
      r.min_gap === null ? "" : t("pcb-min-gap", { gap: show(r.min_gap) }),
      r.mirrored ? t("pcb-mirrored") : "",
    ];
    return [
      h("div", { class: "pcb-report" },
        h("p", { "data-testid": "pcb-result", role: "status" }, parts.filter(Boolean).join(" ")),
        h("ul", { "data-testid": "pcb-warnings", class: "pcb-warnings" }, ...r.warnings.map((w) => h("li", { "data-code": w.code }, this.warning(r, w)))),
        h("p", { class: "note" }, t("pcb-test-power")),
        h("div", { class: "row pcb-next" },
          this.button("layer", "layer.settings_open", "pcb-layer", () => this.leave("layer.settings_open", { index: r.layer })),
          this.button("preview", "preview.open", "pcb-preview", () => this.leave("preview.open", {})))),
    ];
  }
}
