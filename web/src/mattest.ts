// Okno „Test materiałowy” (REQ-07-094…103): płytka testowa, wysłanie do lasera za
// drugim kliknięciem, zapis najlepszego pola w bibliotece i kreator kerfu.

import { h } from "./dom";
import { getLang, t } from "./i18n";
import { show } from "./materials";
import { ToolDialog, ToolDialogHost } from "./tooldialog";

const KINDS = ["grid", "interval", "scan_offset", "focus", "kerf"] as const;
type Kind = (typeof KINDS)[number];
const PARAMS = ["power_max", "speed", "passes", "interval", "pwm_hz", "pulse_ns", "z_offset", "scan_offset"];
const UNITS: Record<string, string> = { power_max: "%", speed: "mm/s", interval: "mm", pwm_hz: "Hz", pulse_ns: "ns", z_offset: "mm", scan_offset: "mm" };
/** Zakres osi po wyborze parametru: punkt wyjścia do zmiany, nie zalecenie. */
const RANGES: Record<string, [string, string, string]> = {
  power_max: ["10", "100", "10"], speed: ["50", "500", "10"], passes: ["1", "5", "5"], interval: ["0.05", "0.3", "6"],
  pwm_hz: ["1000", "5000", "5"], pulse_ns: ["50", "250", "5"], z_offset: ["-5", "5", "11"], scan_offset: ["-0.3", "0.3", "7"],
};
const KEY = "bc.materialTest";
const COMMAND = "test.create";
const WARNINGS = ["z_disabled", "outside_workspace", "small_labels"];

interface AxisDraft {
  param: string;
  from: string;
  to: string;
  steps: string;
}

interface Cell {
  id: number;
  x: number | null;
  y: number | null;
}

interface TestInfo {
  id: number;
  name: string | null;
  kind: Kind | null;
  layer: number;
  x_param: string | null;
  y_param: string | null;
  kerf?: { nominal: number; cuts: number };
  cells: Cell[];
}

const local = (s: string) => (getLang() === "pl" ? s.replace(".", ",") : s);
const axis = (param: string): AxisDraft => {
  const [from, to, steps] = RANGES[param];
  return { param, from: local(from), to: local(to), steps };
};

const DEFAULTS = { width: "100", height: "100", px: "10", py: "10", label_height: "3", title: "", mode: "fill", speed: "", power: "", passes: "", interval: "", label_speed: "", label_power: "", strips: "10" };

export class MaterialTestDialog extends ToolDialog {
  private kind: Kind = "grid";
  private x = axis("power_max");
  private y = axis("speed");
  private o = { ...DEFAULTS };
  private labels = true;
  private tilt = false;
  private layer = "";
  /** Zaznaczenie z chwili otwarcia okna: nowa płytka przejmuje zaznaczenie. */
  private sampleIds: number[] = [];
  private sample = false;
  private labelLayer = "";
  private tests: TestInfo[] = [];
  private current: number | null = null;
  private warnings: { code: string; message: string }[] = [];
  private cell: number | null = null;
  private armed = false;
  private started = false;
  private saved = "";
  private save = { material: "", thickness: "", operation: "" };
  private kerf = { method: "strips", nominal: "", measured: "", cuts: "", layer: "", axis: "both" };
  private kerfResult: { kerf: number; offset: number; layer: number | null } | null = null;

  constructor(host: ToolDialogHost) {
    super(host, "mt", "mattest", "test.close");
    try {
      const s = JSON.parse(localStorage.getItem(KEY) ?? "{}");
      for (const k of Object.keys(DEFAULTS) as (keyof typeof DEFAULTS)[]) if (typeof s[k] === "string") this.o[k] = s[k];
    } catch {
      // bez pamięci przeglądarki
    }
  }

  open(p: { kind?: string } = {}) {
    if (p.kind !== undefined && !KINDS.includes(p.kind as Kind)) throw new Error(`kind: ${KINDS.join(" | ")}`);
    if (p.kind) this.setKind(p.kind as Kind);
    this.armed = this.started = false;
    const sel = new Set(this.host.scene?.selection ?? []);
    this.sampleIds = (this.host.scene?.objects ?? []).filter((o) => sel.has(o.id) && !this.tests.some((x) => x.id === o.id)).map((o) => o.id);
    this.sample = false;
    this.warnings = [];
    this.saved = "";
    this.show();
    void this.load();
    return {};
  }

  private setKind(k: Kind) {
    if (k === this.kind) return;
    this.kind = k;
    this.armed = false;
    if (k === "grid") {
      this.x = axis("power_max");
      this.y = axis("speed");
    } else if (k !== "kerf") this.x = axis(k === "focus" ? "z_offset" : k);
  }

  /** Płytki z dokumentu: okno działa także po wypaleniu i ponownym otwarciu projektu. */
  private async load(select?: number) {
    try {
      this.tests = (await this.host.rpc.execute<{ tests: TestInfo[] }>("test.list", {})).tests;
    } catch (e) {
      this.tests = [];
      this.error = String((e as Error).message ?? e);
    }
    if (!this.root) return;
    this.pick(select ?? (this.test() ? this.current! : this.tests[0]?.id ?? null));
    this.render();
  }

  private test(): TestInfo | undefined {
    return this.tests.find((x) => x.id === this.current);
  }

  private pick(id: number | null) {
    if (id !== this.current) {
      this.cell = null;
      this.armed = this.started = false;
      this.saved = "";
    }
    this.current = id;
    const k = this.test()?.kerf;
    if (k) {
      this.kerf.nominal = show(k.nominal);
      this.kerf.cuts = String(k.cuts);
    }
  }

  // ---------- polecenia ----------

  private params() {
    const n = (id: string, v: string) => this.number(id, v);
    const need = (id: string, v: string) => {
      const r = n(id, v);
      if (r === null) throw new Error(t("td-bad-number", { field: t(`mt-${id}`) }));
      return r;
    };
    const ax = (a: AxisDraft) => ({ param: a.param, from: need("from", a.from), to: need("to", a.to), steps: need("steps", a.steps) });
    const o = this.o;
    const clean = (v: Record<string, unknown>) => Object.fromEntries(Object.entries(v).filter(([, x]) => x !== null && x !== undefined));
    return clean({
      kind: this.kind,
      x: this.kind === "kerf" ? null : ax(this.x),
      y: this.kind === "grid" ? ax(this.y) : null,
      width: need("width", o.width), height: need("height", o.height), at: [need("px", o.px), need("py", o.py)],
      labels: this.labels, label_height: need("label_height", o.label_height), title: o.title.trim() || null, lang: getLang(),
      layer: this.layer ? Number(this.layer) : null, label_layer: this.labels && this.labelLayer ? Number(this.labelLayer) : null,
      settings: clean({ mode: this.kind === "grid" ? o.mode : null, speed: n("speed", o.speed), power_max: n("power", o.power), passes: n("passes", o.passes), interval: n("interval", o.interval) }),
      label_settings: clean({ speed: n("label_speed", o.label_speed), power_max: n("label_power", o.label_power) }),
      tilt: this.kind === "focus" && this.tilt, strips: this.kind === "kerf" ? need("strips", o.strips) : 10,
      sample_ids: this.kind === "grid" && this.sample ? this.sampleIds : null,
    });
  }

  private async create() {
    let p: unknown;
    try {
      p = this.params();
    } catch (e) {
      this.error = String((e as Error).message ?? e);
      return this.render();
    }
    try {
      localStorage.setItem(KEY, JSON.stringify(this.o));
    } catch {
      // tylko wygoda
    }
    this.warnings = [];
    const r = await this.call<{ id: number; warnings: { code: string; message: string }[] }>(COMMAND, p);
    if (!r) return this.render();
    this.warnings = r.warnings;
    await this.host.refresh();
    await this.load(r.id);
    this.box?.querySelector('[data-testid="mt-result"]')?.scrollIntoView({ block: "nearest" });
  }

  /** Drugie kliknięcie: do lasera idzie tylko zaznaczona płytka. */
  private async start(id: number) {
    if (!this.armed) {
      this.armed = true;
      return this.render();
    }
    this.armed = false;
    if ((await this.call("selection.set", { ids: [id] })) && (await this.call("job.start", { selection_only: true }))) this.started = true;
    await this.host.refresh();
    this.render();
  }

  private async saveCell(test: TestInfo) {
    let thickness: number | null;
    try {
      thickness = this.number("save-thickness", this.save.thickness);
    } catch (e) {
      this.error = String((e as Error).message ?? e);
      return this.render();
    }
    const r = await this.call<{ entry: { material: string } }>("material.from_layer", { layer: test.layer, object: this.cell, material: this.save.material, thickness, operation: this.save.operation, device: this.host.scene?.device?.name ?? null });
    if (r) this.saved = t("mt-saved", { name: r.entry.material });
    this.render();
  }

  private async calc() {
    const k = this.kerf;
    let p: unknown;
    try {
      const need = (id: string, v: string) => {
        const n = this.number(id, v);
        if (n === null) throw new Error(t("td-bad-number", { field: t(`mt-${id}`) }));
        return n;
      };
      p = { method: k.method, nominal: need("nominal", k.nominal), measured: need("measured", k.measured), cuts: k.method === "strips" ? need("cuts", k.cuts) : null, layer: k.layer ? Number(k.layer) : null, axis: k.axis };
    } catch (e) {
      this.error = String((e as Error).message ?? e);
      return this.render();
    }
    this.kerfResult = (await this.call<{ kerf: number; offset: number; layer: number | null }>("test.kerf_calc", p)) ?? null;
    if (this.kerfResult?.layer !== null) await this.host.refresh();
    this.render();
  }

  // ---------- widok ----------

  private num(id: string, k: keyof typeof DEFAULTS, unit?: string, placeholder?: string) {
    return this.text(id, COMMAND, this.o[k], (v) => (this.o[k] = v), { decimal: true, unit, placeholder });
  }

  private axisRow(id: "x" | "y", a: AxisDraft, params: string[]) {
    const other = id === "x" ? this.y : this.x;
    const input = (k: "from" | "to" | "steps") => {
      const el = h("input", { type: "text", inputmode: "decimal", class: "short", "data-testid": `mt-${id}-${k}`, "data-command": COMMAND, title: t(`mt-${k}.title`), "aria-label": `${t(`mt-axis-${id}`)}: ${t(`mt-${k}`)}`, value: a[k], autocomplete: "off" });
      el.addEventListener("input", () => (a[k] = el.value));
      return h("label", { class: "mt-cell" }, h("span", {}, t(`mt-${k}`)), el);
    };
    const sel = h("select", { "data-testid": `mt-${id}-param`, "data-command": COMMAND, title: t(`mt-axis-${id}.title`), "aria-label": t(`mt-axis-${id}`), disabled: params.length < 2 },
      ...params.map((p) => h("option", { value: p, selected: p === a.param, disabled: this.kind === "grid" && p === other.param }, `${t(`mt-param-${p}`)}${UNITS[p] ? ` [${UNITS[p]}]` : ""}`)));
    sel.addEventListener("change", () => {
      Object.assign(a, axis(sel.value));
      this.render();
    });
    return h("div", { class: "mt-axis" }, h("label", { class: "mt-cell grow" }, h("span", {}, t(`mt-axis-${id}`)), sel), input("from"), input("to"), input("steps"));
  }

  private axes(): HTMLElement[] {
    if (this.kind === "kerf") return [];
    if (this.kind === "grid") return [this.axisRow("x", this.x, PARAMS), this.axisRow("y", this.y, PARAMS)];
    return [this.axisRow("x", this.x, [this.x.param])];
  }

  protected view() {
    const used = this.kind === "grid" ? [this.x.param, this.y.param] : this.kind === "kerf" ? [] : [this.x.param];
    const layers = (auto: string) => [{ value: "", label: t(auto) }, ...this.layerOptions()];
    const free = (p: string) => !used.includes(p);
    const filled = this.kind === "grid" ? this.o.mode !== "line" : this.kind === "interval" || this.kind === "scan_offset";
    return [
      h("div", { class: "mt-kinds", role: "group", "aria-label": t("mt-kind") }, ...KINDS.map((k) => this.button(`kind-${k}`, "test.open", () => {
        this.setKind(k);
        this.render();
      }, { pressed: k === this.kind }))),
      h("p", { class: "muted" }, t(`mt-about-${this.kind}`)),
      ...this.axes(),
      this.kind === "focus" ? this.check("tilt", COMMAND, this.tilt, (v) => {
        this.tilt = v;
        if (v && this.x.from.startsWith("-")) Object.assign(this.x, { from: "0", to: "10" });
        this.render();
      }) : "",
      h("fieldset", { class: "td-group" }, h("legend", {}, t("mt-group-plate")), h("div", { class: "td-grid" },
        this.num("width", "width", "mm"), this.num("height", "height", "mm"), this.num("px", "px", "mm"), this.num("py", "py", "mm"),
        this.text("title-text", COMMAND, this.o.title, (v) => (this.o.title = v)), this.num("label_height", "label_height", "mm"),
        this.check("labels", COMMAND, this.labels, (v) => {
          this.labels = v;
          this.render();
        }),
        this.kind === "kerf" ? this.num("strips", "strips") : "",
        this.kind === "grid" && this.sampleIds.length ? this.check("sample", COMMAND, this.sample, (v) => (this.sample = v)) : "")),
      h("fieldset", { class: "td-group" }, h("legend", {}, t("mt-group-settings")), h("div", { class: "td-grid" },
        this.select("layer", COMMAND, this.layer, layers("mt-layer-auto"), (v) => (this.layer = v)),
        this.kind === "grid" ? this.select("mode", COMMAND, this.o.mode, ["fill", "line", "fill_line", "offset_fill"], (v) => {
          this.o.mode = v;
          this.render();
        }, { optionKey: "mode" }) : "",
        free("speed") ? this.num("speed", "speed", "mm/s", t("mt-from-layer")) : "", free("power_max") ? this.num("power", "power", "%", t("mt-from-layer")) : "",
        free("passes") ? this.num("passes", "passes", undefined, t("mt-from-layer")) : "", filled && free("interval") ? this.num("interval", "interval", "mm", t("mt-from-layer")) : "")),
      this.labels ? h("fieldset", { class: "td-group" }, h("legend", {}, t("mt-group-labels")), h("div", { class: "td-grid" },
        this.select("label-layer", COMMAND, this.labelLayer, layers("mt-layer-auto"), (v) => (this.labelLayer = v)),
        this.num("label_speed", "label_speed", "mm/s", t("mt-from-layer")), this.num("label_power", "label_power", "%", t("mt-from-layer")))) : "",
      h("p", { class: "note" }, t("mt-safety")),
      this.errorLine(),
      h("div", { class: "row" },
        this.button("library", "material.open", () => {
          this.host.exec("test.close");
          this.host.exec("material.open");
        }),
        h("span", { class: "grow" }),
        this.button("close", "test.close", () => this.host.exec("test.close")),
        this.button("create", COMMAND, () => void this.create(), { cls: "primary" })),
      ...this.result(),
      ...(this.kind === "kerf" ? [this.kerfWizard()] : []),
    ];
  }

  private warning(w: { code: string; message: string }) {
    return WARNINGS.includes(w.code) ? t(`mt-warn-${w.code.replaceAll("_", "-")}`) : getLang() === "pl" ? w.message : t("mt-warn-param-unsupported");
  }

  /** Płytka z dokumentu: wysłanie do lasera i zapis wybranego pola. */
  private result(): HTMLElement[] {
    const r = this.test();
    if (!r) return [];
    const device = this.host.scene?.device?.name;
    const parts: HTMLElement[] = [];
    if (this.tests.length > 1) parts.push(this.select("plate", "test.list", String(r.id), this.tests.map((x) => ({ value: String(x.id), label: x.name ?? String(x.id) })), (v) => {
      this.pick(Number(v));
      this.render();
    }));
    if (this.warnings.length) parts.push(h("ul", { class: "td-warnings", "data-testid": "mt-warnings" }, ...this.warnings.map((w) => h("li", { "data-code": w.code }, this.warning(w)))));
    parts.push(h("div", { class: "row mt-send" },
      this.button("preview", "preview.open", async () => {
        await this.call("selection.set", { ids: [r.id] }, false);
        await this.host.refresh();
        this.host.exec("test.close");
        this.host.exec("preview.open", {});
      }),
      this.button("start", "job.start", () => void this.start(r.id), { key: this.armed ? "start-now" : "start", cls: this.armed ? "start-btn" : "", disabled: !device }),
      h("span", { class: this.armed ? "error" : "muted", role: "status", "data-testid": "mt-start-info" },
        !device ? t("mt-no-device") : this.armed ? t("mt-start-ask", { device }) : this.started ? t("mt-started") : "")));
    const values = r.cells.filter((c) => c.x !== null || c.y !== null);
    if (values.length) parts.push(...this.picker(r, values));
    return [h("fieldset", { class: "td-group", "data-testid": "mt-result" }, h("legend", {}, t("mt-group-result", { name: r.name ?? "" })), ...parts)];
  }

  private picker(r: TestInfo, cells: Cell[]): HTMLElement[] {
    const uniq = (k: "x" | "y") => [...new Set(cells.map((c) => c[k]))].sort((a, b) => (a ?? 0) - (b ?? 0));
    const [xs, ys] = [uniq("x"), uniq("y").reverse()];
    const name = (p: string | null, v: number | null) => (p === null || v === null ? "" : `${t(`mt-param-${p}`)} ${show(v)}${UNITS[p] ? ` ${UNITS[p]}` : ""}`);
    const label = (c: Cell) => [name(r.x_param, c.x), name(r.y_param, c.y)].filter(Boolean).join(", ");
    const chosen = cells.find((c) => c.id === this.cell);
    const at = (x: number | null, y: number | null) => {
      const c = cells.find((q) => q.x === x && q.y === y);
      if (!c) return h("td", {});
      return h("td", {}, h("button", {
        type: "button", "data-testid": `mt-field-${c.id}`, "data-command": "material.from_layer", title: label(c), "aria-label": label(c), "aria-pressed": String(c.id === this.cell),
        onclick: () => {
          this.cell = c.id;
          this.saved = "";
          this.render();
        },
      }));
    };
    const out: HTMLElement[] = [
      h("p", {}, t("mt-pick")),
      h("div", { class: "mt-table" }, h("table", { "data-testid": "mt-fields" },
        h("tbody", {}, ...ys.map((y) => h("tr", {}, h("th", { scope: "row" }, y === null ? "" : show(y)), ...xs.map((x) => at(x, y))))),
        h("tfoot", {}, h("tr", {}, h("td", {}), ...xs.map((x) => h("th", { scope: "col" }, x === null ? "" : show(x))))))),
    ];
    if (!chosen) return out;
    const f = (id: string, k: keyof typeof this.save, o: { decimal?: boolean; unit?: string } = {}) => this.text(`save-${id}`, "material.from_layer", this.save[k], (v) => (this.save[k] = v), o);
    out.push(
      h("p", { "data-testid": "mt-chosen" }, t("mt-chosen", { values: label(chosen) })),
      h("div", { class: "td-grid" }, f("material", "material"), f("thickness", "thickness", { decimal: true, unit: "mm" }), f("operation", "operation")),
      h("div", { class: "row" }, h("span", { class: "muted grow", role: "status", "data-testid": "mt-saved" }, this.saved), this.button("save", "material.from_layer", () => void this.saveCell(r), { cls: "primary" })));
    return out;
  }

  private kerfWizard(): HTMLElement {
    const cmd = "test.kerf_calc";
    const k = this.kerf;
    const r = this.kerfResult;
    const f = (id: "nominal" | "measured" | "cuts", unit?: string) => this.text(id, cmd, k[id], (v) => (k[id] = v), { decimal: true, unit });
    return h("fieldset", { class: "td-group", "data-testid": "mt-kerf" }, h("legend", {}, t("mt-group-kerf")),
      h("p", { class: "muted" }, t(`mt-kerf-help-${k.method}`)),
      h("div", { class: "td-grid" },
        this.select("method", cmd, k.method, ["strips", "part", "hole"], (v) => {
          k.method = v;
          this.kerfResult = null;
          this.render();
        }),
        f("nominal", "mm"), f("measured", "mm"), k.method === "strips" ? f("cuts") : "",
        this.select("kerf-layer", cmd, k.layer, [{ value: "", label: t("mt-kerf-no-layer") }, ...this.layerOptions()], (v) => (k.layer = v)),
        this.select("axis", cmd, k.axis, ["both", "x", "y"], (v) => (k.axis = v))),
      h("div", { class: "row" },
        h("span", { class: "grow", role: "status", "data-testid": "mt-kerf-result" }, r ? t(r.layer === null ? "mt-kerf-result" : "mt-kerf-applied", { kerf: show4(r.kerf), offset: show4(r.offset) }) : ""),
        this.button("calc", cmd, () => void this.calc(), { cls: "primary" })));
  }
}

/** Kerf ma sens do setnych, a połowa do tysięcznych milimetra. */
const show4 = (v: number) => local(String(Math.round(v * 1e4) / 1e4));
