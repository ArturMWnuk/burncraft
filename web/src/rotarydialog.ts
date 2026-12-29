// Okno „Obrotnica i tryby specjalne” (M5.3, ADR 0024): obrotnica z konfiguracjami produktów,
// podajnik, środek przedmiotu z punktów krawędzi, mapa wysokości z sondy i nazwy dwóch laserów.

import { h } from "./dom";
import { t } from "./i18n";
import { local } from "./pncdialog";
import { ToolDialog, ToolDialogHost } from "./tooldialog";

type Point = [number, number];

interface Rotary {
  enabled: boolean;
  kind: "roller" | "chuck";
  axis: "y" | "a";
  mm_per_rev: number;
  object_diameter: number;
  roller_diameter: number;
  invert: boolean;
  section: number;
  travel_only: boolean;
  taper?: { x: Point; diameter: Point } | null;
}

interface RotaryResult {
  settings: Rotary;
  circumference: number;
  axis_per_mm: number;
  axis_per_degree: number;
}

interface Feeder {
  enabled: boolean;
  axis: "manual" | "a" | "y";
  section: number;
  axis_per_mm: number;
}

interface Laser2 {
  enabled: boolean;
  offset: Point;
  name1?: string;
  name2?: string;
}

interface Heights {
  map: { cols: number; rows: number; z: number[]; area: [number, number, number, number]; focus: number } | null;
  range: Point | null;
  probing: Point | null;
}

interface Center {
  center: Point;
  diameter: number;
  error: number;
}

const TABS = ["rotary", "feeder", "center", "height", "source"] as const;
type Tab = (typeof TABS)[number];
const TURNS = [-90, -10, 10, 90];
const STEPS = ["0.1", "1", "10", "50"];

/** Pola obrotnicy jako teksty; liczby czyta dopiero zapis. */
const rotaryDraft = (r: Rotary) => ({
  enabled: r.enabled, kind: r.kind as string, axis: r.axis as string, invert: r.invert, travel: r.travel_only,
  mm: local(r.mm_per_rev, 4), object: local(r.object_diameter, 3), roller: local(r.roller_diameter, 3), section: local(r.section, 3),
  taper: !!r.taper,
  x0: local(r.taper?.x[0] ?? 0, 3), x1: local(r.taper?.x[1] ?? 100, 3),
  d0: local(r.taper?.diameter[0] ?? r.object_diameter, 3), d1: local(r.taper?.diameter[1] ?? r.object_diameter, 3),
});
const feederDraft = (f: Feeder) => ({ enabled: f.enabled, axis: f.axis as string, section: local(f.section, 3), mm: local(f.axis_per_mm, 4) });
const laserDraft = (l: Laser2 | null) => ({ enabled: !!l?.enabled, x: local(l?.offset?.[0] ?? 0, 3), y: local(l?.offset?.[1] ?? 0, 3), name1: l?.name1 ?? "", name2: l?.name2 ?? "" });

export class RotaryDialog extends ToolDialog {
  private tab: Tab = "rotary";
  private opened = 0;
  private message = "";
  private loaded = "";
  private info: RotaryResult | null = null;
  private r = rotaryDraft({ enabled: false, kind: "roller", axis: "y", mm_per_rev: 100, object_diameter: 80, roller_diameter: 20, invert: false, section: 0, travel_only: false });
  private f = feederDraft({ enabled: false, axis: "manual", section: 200, axis_per_mm: 1 });
  private l = laserDraft(null);
  private presets: { name: string }[] = [];
  private preset = "";
  private presetName = "";
  private step = "10";
  private points: Point[] = [];
  private center: Center | null = null;
  private heights: Heights = { map: null, range: null, probing: null };
  private probe = { cols: "3", rows: "3", depth: "10", feed: "2", clearance: "2", x: "0", y: "0" };
  private probing = false;
  /** Pozycja robocza; `null` = nie ma połączonej maszyny. */
  private head: Point | null = null;
  private headLine = h("output", { "data-testid": "rot-head" });
  private heightLine = h("p", { "data-testid": "rot-height" });

  constructor(host: ToolDialogHost) {
    super(host, "rot", "rotary", "rotary.close");
  }

  open(p: { tab?: Tab } = {}) {
    if (p.tab && !TABS.includes(p.tab)) throw new Error(`tab: ${TABS.join(" | ")}`);
    if (p.tab) this.tab = p.tab;
    this.message = "";
    if (this.root) {
      this.render();
      return {};
    }
    this.loaded = "";
    const n = ++this.opened;
    this.show();
    void this.load();
    void this.watch(n);
    return {};
  }

  close() {
    this.opened++;
    this.points = [];
    this.center = null;
    return super.close();
  }

  retranslate() {
    this.message = "";
    super.retranslate();
  }

  refresh() {
    // w trakcie pomiaru zmienia się tylko licznik: przerysowanie zabierałoby przycisk Przerwij
    if (this.root && !this.busy && !this.probing) void this.load();
  }

  private async load() {
    const n = this.opened;
    const get = <T>(id: string, params: unknown = {}) => this.host.rpc.execute<T>(id, params);
    try {
      const [info, feeder, gcode, presets, heights] = await Promise.all([
        get<RotaryResult>("rotary.settings"), get<{ settings: Feeder }>("feeder.settings"), get<{ laser2?: Laser2 | null }>("gcode.settings", { settings: {} }),
        get<{ presets: { name: string }[] }>("rotary.presets"), get<Heights>("height.status")]);
      if (n !== this.opened) return;
      this.presets = presets.presets;
      this.heights = heights;
      if (!this.presets.some((p) => p.name === this.preset)) this.preset = this.presets[0]?.name ?? "";
      // wpisywane wartości zostają, dopóki projekt się nie zmienił
      const key = JSON.stringify([info, feeder, gcode.laser2]);
      if (key !== this.loaded) {
        this.loaded = key;
        this.info = info;
        this.r = rotaryDraft(info.settings);
        this.f = feederDraft(feeder.settings);
        this.l = laserDraft(gcode.laser2 ?? null);
      }
    } catch (e) {
      this.error = String((e as Error).message ?? e);
    }
    this.render();
  }

  /** Pozycja głowicy, dopóki okno jest otwarte. */
  private async watch(n: number) {
    while (n === this.opened && this.root) {
      let head: Point | null = null;
      try {
        const w = (await this.host.rpc.execute<{ state: { wpos: number[] } }>("machine.status", {})).state.wpos;
        head = [w[0], w[1]];
      } catch {
        // brak połączonej maszyny
      }
      if (n !== this.opened) return;
      const change = !head !== !this.head;
      this.head = head;
      this.headLine.textContent = head ? t("rot-head", { x: local(head[0]), y: local(head[1]) }) : t("rot-no-machine");
      if (change) this.render();
      await new Promise((r) => setTimeout(r, 250));
    }
  }

  private async act<T>(id: string, params: unknown, done?: (r: T) => string) {
    this.message = "";
    const r = await this.call<T>(id, params);
    if (r !== undefined) {
      this.message = done?.(r) ?? "";
      await this.load();
      await this.host.refresh();
    }
    this.render();
    return r;
  }

  private guard(f: () => unknown) {
    try {
      f();
    } catch (e) {
      this.error = (e as Error).message;
      this.render();
    }
  }

  private need(id: string, text: string): number {
    const v = this.number(id, text);
    if (v === null) throw new Error(t("td-bad-number", { field: t(`rot-${id}`) }));
    return v;
  }

  // ---------- działania ----------

  private saveRotary() {
    const r = this.r;
    const taper = r.taper
      ? { x: [this.need("x0", r.x0), this.need("x1", r.x1)], diameter: [this.need("d0", r.d0), this.need("d1", r.d1)] }
      : null;
    void this.act("rotary.settings", {
      settings: {
        enabled: r.enabled, kind: r.kind, axis: r.axis, invert: r.invert, travel_only: r.travel,
        mm_per_rev: this.need("mm", r.mm), object_diameter: this.need("object", r.object), roller_diameter: this.need("roller", r.roller),
        section: this.need("section", r.section), taper,
      },
    }, () => t(r.enabled ? "rot-saved-on" : "rot-saved-off"));
  }

  private saveFeeder() {
    const f = this.f;
    void this.act("feeder.settings", { settings: { enabled: f.enabled, axis: f.axis, section: this.need("f-section", f.section), axis_per_mm: this.need("f-mm", f.mm) } },
      () => t(f.enabled ? "rot-f-saved-on" : "rot-f-saved-off"));
  }

  private saveLaser() {
    const l = this.l;
    void this.act("gcode.settings", { settings: { laser2: { enabled: l.enabled, offset: [this.need("s-x", l.x), this.need("s-y", l.y)], name1: l.name1.trim(), name2: l.name2.trim() } } },
      () => t("rot-s-saved"));
  }

  private async addPoint() {
    if (!this.head) return;
    this.points.push([...this.head]);
    this.center = null;
    if (this.points.length > 1) this.center = (await this.call<Center>("device.center", { points: this.points })) ?? null;
    this.render();
  }

  /** Pomiar punkt po punkcie: między punktami działa przerwanie. */
  private async measure() {
    const p = this.probe;
    const params = {
      cols: this.need("cols", p.cols), rows: this.need("rows", p.rows), depth: this.need("depth", p.depth), feed: this.need("feed", p.feed),
      clearance: this.need("clearance", p.clearance), offset: [this.need("off-x", p.x), this.need("off-y", p.y)],
    };
    this.message = "";
    const start = await this.call<Heights>("height.probe", params);
    if (!start) return this.render();
    const n = this.opened;
    this.heights = start;
    this.probing = true;
    this.render();
    try {
      while (this.probing && n === this.opened && this.heights.probing) {
        this.host.commandLog.push("height.probe_step");
        this.heights = await this.host.rpc.execute<Heights>("height.probe_step", {});
        this.showHeight();
      }
      if (this.heights.map) this.message = t("rot-probed");
    } catch (e) {
      this.error = String((e as Error).message ?? e);
    }
    if (!this.heights.map) {
      this.heights = await this.host.rpc.execute<Heights>("height.clear", {}).catch(() => ({ map: null, range: null, probing: null }));
      if (!this.error) this.message = t("rot-probe-stopped");
    }
    this.probing = false;
    if (n === this.opened) this.render();
  }

  // ---------- widok ----------

  private rotaryTab(): (Node | string)[] {
    const r = this.r;
    const i = this.info;
    const f = (id: string, value: string, set: (v: string) => void, unit = "mm") => this.text(id, "rotary.settings", value, set, { decimal: true, unit });
    const ready = !!this.head && !!i?.settings.enabled;
    const turn = (deg: number) =>
      h("button", {
        type: "button", "data-testid": `rot-turn-${deg}`, "data-command": "rotary.jog", title: t("rot-turn.title", { angle: deg }), disabled: this.busy || !ready,
        onclick: () => void this.act("rotary.jog", { degrees: deg }),
      }, `${deg > 0 ? "+" : "−"}${Math.abs(deg)}°`);
    return [
      h("fieldset", { class: "td-group" }, h("legend", {}, t("rot-presets")),
        h("div", { class: "row" },
          this.presets.length
            ? this.select("preset", "rotary.preset_apply", this.preset, this.presets.map((p) => ({ value: p.name, label: p.name })), (v) => (this.preset = v))
            : h("span", { class: "muted", "data-testid": "rot-no-presets" }, t("rot-no-presets")),
          this.button("preset-apply", "rotary.preset_apply", () => void this.act("rotary.preset_apply", { name: this.preset }, () => t("rot-saved-on")), { disabled: !this.preset }),
          this.button("preset-delete", "rotary.preset_delete", () => void this.act("rotary.preset_delete", { name: this.preset }), { disabled: !this.preset })),
        h("div", { class: "row" },
          this.text("preset-name", "rotary.preset_save", this.presetName, (v) => (this.presetName = v), { placeholder: t("rot-preset-example") }),
          this.button("preset-save", "rotary.preset_save", () => {
            const name = this.presetName.trim();
            if (name) void this.act("rotary.preset_save", { name }, () => t("rot-preset-saved", { name })).then(() => (this.preset = name, this.render()));
          }))),
      h("fieldset", { class: "td-group" }, h("legend", {}, t("rot-machine")),
        this.check("enabled", "rotary.settings", r.enabled, (v) => (r.enabled = v)),
        h("p", { class: "muted" }, t(`rot-hint-${r.kind}`)),
        h("div", { class: "pnc-fields" },
          this.select("kind", "rotary.settings", r.kind, ["roller", "chuck"], (v) => (r.kind = v, this.render())),
          this.select("axis", "rotary.settings", r.axis, ["y", "a"], (v) => (r.axis = v)),
          f("object", r.object, (v) => (r.object = v)),
          ...(r.kind === "roller" ? [f("roller", r.roller, (v) => (r.roller = v))] : []),
          f("mm", r.mm, (v) => (r.mm = v)),
          f("section", r.section, (v) => (r.section = v))),
        this.check("invert", "rotary.settings", r.invert, (v) => (r.invert = v)),
        this.check("travel", "rotary.settings", r.travel, (v) => (r.travel = v)),
        this.check("taper", "rotary.settings", r.taper, (v) => (r.taper = v, this.render())),
        ...(r.taper ? [h("div", { class: "pnc-fields" }, f("x0", r.x0, (v) => (r.x0 = v)), f("d0", r.d0, (v) => (r.d0 = v)), f("x1", r.x1, (v) => (r.x1 = v)), f("d1", r.d1, (v) => (r.d1 = v)))] : []),
        h("div", { class: "row" }, this.button("save", "rotary.settings", () => this.guard(() => this.saveRotary()), { cls: "primary" }),
          i ? h("span", { class: "muted", "data-testid": "rot-info" }, t("rot-info", { size: local(i.circumference), move: local(i.axis_per_degree * 90, 3) })) : "")),
      h("fieldset", { class: "td-group" }, h("legend", {}, t("rot-check")),
        h("p", { class: "muted" }, t("rot-check-hint")),
        h("div", { class: "row" }, ...TURNS.map(turn),
          this.button("full", "rotary.jog", () => void this.act("rotary.jog", { degrees: 360 }), { disabled: !ready }),
          this.button("stop", "device.jog_cancel", () => void this.act("device.jog_cancel", {}), { disabled: !this.head })),
        h("p", { class: "muted" }, this.headLine)),
    ];
  }

  private feederTab(): (Node | string)[] {
    const f = this.f;
    return [
      h("p", { class: "muted" }, t("rot-f-hint")),
      this.check("f-enabled", "feeder.settings", f.enabled, (v) => (f.enabled = v)),
      h("div", { class: "pnc-fields" },
        this.select("f-axis", "feeder.settings", f.axis, ["manual", "a", "y"], (v) => (f.axis = v, this.render())),
        this.text("f-section", "feeder.settings", f.section, (v) => (f.section = v), { decimal: true, unit: "mm" }),
        ...(f.axis === "manual" ? [] : [this.text("f-mm", "feeder.settings", f.mm, (v) => (f.mm = v), { decimal: true, unit: "mm" })])),
      h("p", { class: "muted" }, t(`rot-f-about-${f.axis}`)),
      h("div", { class: "row" }, this.button("f-save", "feeder.settings", () => this.guard(() => this.saveFeeder()), { cls: "primary" })),
    ];
  }

  private pad(): HTMLElement {
    const go = (id: string, axis: "x" | "y", sign: number, label: string) =>
      h("button", {
        type: "button", class: `pnc-${id}`, "data-testid": `rot-jog-${id}`, "data-command": "device.jog", title: t("pnc-jog.title", { dir: label }), "aria-label": t("pnc-jog.title", { dir: label }),
        disabled: !this.head, onclick: () => void this.act("device.jog", { axis, distance: sign * Number(this.step) }),
      }, label);
    return h("div", { class: "pnc-jog" },
      h("div", { class: "pnc-pad" }, go("up", "y", 1, "↑"), go("left", "x", -1, "←"), go("right", "x", 1, "→"), go("down", "y", -1, "↓")),
      h("div", { class: "pnc-side" }, this.headLine,
        this.select("step", "device.jog", this.step, STEPS.map((v) => ({ value: v, label: `${local(Number(v), 1)} mm` })), (v) => (this.step = v)),
        h("div", { class: "row" }, this.button("stop", "device.jog_cancel", () => void this.act("device.jog_cancel", {}), { disabled: !this.head }))));
  }

  private centerTab(): (Node | string)[] {
    const c = this.center;
    const go = (action: "move" | "origin") => () => void this.act("device.center", { points: this.points, action }, () => t(`rot-center-${action}-done`));
    return [
      h("p", { class: "muted" }, t("rot-center-hint")),
      this.pad(),
      h("div", { class: "row" },
        this.button("point-add", "device.center", () => void this.addPoint(), { cls: "primary", disabled: !this.head }),
        this.button("points-clear", "device.center", () => {
          this.points = [];
          this.center = null;
          this.render();
        }, { disabled: !this.points.length })),
      this.points.length
        ? h("ol", { class: "rot-points", "data-testid": "rot-points" }, ...this.points.map((p) => h("li", {}, `${local(p[0])}; ${local(p[1])} mm`)))
        : h("p", { class: "muted" }, t("rot-no-points")),
      ...(c
        ? [
          h("p", { "data-testid": "rot-center" }, t("rot-center", { x: local(c.center[0]), y: local(c.center[1]), size: local(c.diameter), error: local(c.error) })),
          h("div", { class: "row" },
            this.button("center-move", "device.center", go("move"), { disabled: !this.head }),
            this.button("center-origin", "device.center", go("origin"), { disabled: !this.head }),
            this.button("center-use", "rotary.settings", () => void this.act("rotary.settings", { settings: { object_diameter: Math.round(c.diameter * 1000) / 1000 } }, () => t("rot-center-used")))),
        ]
        : []),
    ];
  }

  private showHeight() {
    const { range, probing } = this.heights;
    this.heightLine.textContent = probing ? t("rot-h-probing", { done: probing[0], all: probing[1] })
      : range ? t("rot-h-on", { low: local(range[0]), high: local(range[1]) })
        : t("rot-h-off");
  }

  private heightTable(): HTMLElement | null {
    const { map: m, range } = this.heights;
    if (!m || !range) return null;
    const [lo, hi] = [Math.min(...m.z), Math.max(...m.z)];
    // duża siatka: sam zakres wysokości
    if (m.cols > 12 || m.rows > 20) return null;
    const row = (r: number) => h("tr", {}, ...Array.from({ length: m.cols }, (_, c) => {
      const z = m.z[r * m.cols + c];
      const k = hi > lo ? (z - lo) / (hi - lo) : 0;
      return h("td", { style: `background: color-mix(in srgb, var(--accent) ${Math.round(k * 45)}%, transparent)` }, local(z - lo + range[0]));
    }));
    // tylny rząd stołu u góry, jak na kanwie
    return h("table", { class: "rot-map", "data-testid": "rot-map" }, h("caption", { class: "muted" }, t("rot-map-caption")), h("tbody", {}, ...Array.from({ length: m.rows }, (_, i) => row(m.rows - 1 - i))));
  }

  private heightTab(): (Node | string)[] {
    const p = this.probe;
    const { map } = this.heights;
    this.showHeight();
    const f = (id: string, value: string, set: (v: string) => void, unit?: string) => this.text(id, "height.probe", value, set, { decimal: true, unit });
    return [
      h("p", { class: "muted" }, t("rot-h-hint")),
      h("div", { class: "pnc-fields" },
        f("cols", p.cols, (v) => (p.cols = v)), f("rows", p.rows, (v) => (p.rows = v)),
        f("depth", p.depth, (v) => (p.depth = v), "mm"), f("clearance", p.clearance, (v) => (p.clearance = v), "mm"),
        f("feed", p.feed, (v) => (p.feed = v), "mm/s"),
        f("off-x", p.x, (v) => (p.x = v), "mm"), f("off-y", p.y, (v) => (p.y = v), "mm")),
      h("div", { class: "row" },
        this.button("probe", "height.probe", () => { this.measure().catch((e) => { this.error = (e as Error).message; this.render(); }); }, { cls: "primary", disabled: !this.head || this.probing }),
        this.button("probe-stop", "height.clear", () => (this.probing = false), { disabled: !this.probing }),
        this.button("height-clear", "height.clear", () => void this.act("height.clear", {}), { disabled: !map || this.probing })),
      this.heightLine,
      this.heightTable() ?? "",
    ];
  }

  private sourceTab(): (Node | string)[] {
    const l = this.l;
    return [
      h("p", { class: "muted" }, t("rot-s-hint")),
      this.check("s-enabled", "gcode.settings", l.enabled, (v) => (l.enabled = v)),
      h("div", { class: "pnc-fields" },
        this.text("s-name1", "gcode.settings", l.name1, (v) => (l.name1 = v), { placeholder: t("rot-s-example1") }),
        this.text("s-name2", "gcode.settings", l.name2, (v) => (l.name2 = v), { placeholder: t("rot-s-example2") }),
        this.text("s-x", "gcode.settings", l.x, (v) => (l.x = v), { decimal: true, unit: "mm" }),
        this.text("s-y", "gcode.settings", l.y, (v) => (l.y = v), { decimal: true, unit: "mm" })),
      h("div", { class: "row" }, this.button("s-save", "gcode.settings", () => this.guard(() => this.saveLaser()), { cls: "primary" })),
    ];
  }

  protected view(): (Node | string)[] {
    const views = { rotary: () => this.rotaryTab(), feeder: () => this.feederTab(), center: () => this.centerTab(), height: () => this.heightTab(), source: () => this.sourceTab() };
    // pola dopiero po wczytaniu projektu: wcześniejszy wpis zostałby nadpisany
    return [
      h("div", { class: "seg rot-tabs", role: "group", "aria-label": t("rot-title") }, ...TABS.map((id) =>
        h("button", { type: "button", "data-testid": `rot-tab-${id}`, "data-command": "rotary.open", title: t(`rot-tab-${id}.title`), "aria-pressed": String(this.tab === id), disabled: this.probing, onclick: () => this.host.exec("rotary.open", { tab: id }) }, t(`rot-tab-${id}`)))),
      h("div", { class: "pnc-body", "data-scroll": "body" }, ...(this.loaded ? views[this.tab]() : [])),
      this.errorLine(),
      h("p", { class: "muted mat-message", role: "status", "data-testid": "rot-message" }, this.message),
      h("div", { class: "row" }, h("span", { class: "muted grow" }, t("rot-safety")), this.button("close", "rotary.close", () => this.host.exec("rotary.close"))),
    ];
  }
}
