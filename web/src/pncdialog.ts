// Okno „Print & Cut” (REQ-11-012…015, ADR 0023): znaczniki wokół projektu, pomiar ich położenia
// głowicą, czerwonym punktem albo kamerą i korekta położenia zadania.

import { h, num } from "./dom";
import { fileDialog } from "./filedialog";
import { getLang, t } from "./i18n";
import { ToolDialog, ToolDialogHost } from "./tooldialog";

type Point = [number, number];

interface Mark {
  mark: number;
  tag: string | null;
  design: Point;
  size: number;
  measured: Point | null;
  via: "head" | "pointer" | "point" | "camera" | null;
  expected: Point;
  error: number | null;
}

/** Czynna korekta położenia zadania. */
export interface Active {
  origin: "marks" | "material";
  points: number;
  rotation: number;
  scale: Point;
  skew: number;
  shift: Point;
  moved: Point;
  rms: number | null;
  max: number | null;
  warnings: string[];
}

export interface Status {
  marks: Mark[];
  active: Active | null;
}

interface Pointer {
  name: string;
  pointer_offset?: Point;
  pointer_on?: string;
  pointer_off?: string;
}

const STEPS = ["0.1", "1", "10", "50"];

export const local = (v: number, d = 2) => {
  const s = num(Math.round(v * 10 ** d) / 10 ** d);
  return getLang() === "pl" ? s.replace(".", ",") : s;
};
const at = (p: Point) => `${local(p[0], 1)}; ${local(p[1], 1)}`;

/** Opis korekty: obrót, przesunięcie, skala, skos, błąd i ostrzeżenia. */
export function describe(a: Active): HTMLElement {
  const stretched = a.scale.some((s) => Math.abs(s - 1) > 5e-5) || Math.abs(a.skew) > 5e-3;
  return h("div", { class: "pnc-result", "data-testid": "pnc-result" },
    h("strong", {}, t(`pnc-active-${a.origin}`)),
    h("span", {}, t("pnc-moved", { angle: local(a.rotation), x: local(a.moved[0]), y: local(a.moved[1]) })),
    stretched ? h("span", {}, t("pnc-stretched", { x: local(a.scale[0] * 100), y: local(a.scale[1] * 100), skew: local(a.skew) })) : null,
    a.max === null ? null : h("span", {}, t("pnc-error-size", { rms: local(a.rms ?? 0), max: local(a.max) })),
    ...a.warnings.map((w) => h("span", { class: "cam-warn", "data-code": w }, t(`pnc-warn-${w}`))));
}

export class PncDialog extends ToolDialog {
  private status: Status = { marks: [], active: null };
  private opened = 0;
  private message = "";
  private add = { count: "4", kind: "tag", size: "10", margin: "5" };
  private step = "1";
  private mode = "auto";
  private height = "";
  /** `null` = nie ma połączonej maszyny. */
  private head: Point | null = null;
  private headLine = h("output", { "data-testid": "pnc-head" });
  private profile: Pointer | null = null;
  private pointer = { x: "", y: "", on: "", off: "" };
  private pointerOpen = false;

  constructor(host: ToolDialogHost) {
    super(host, "pnc", "pnc", "pnc.close");
  }

  open() {
    this.message = "";
    const n = ++this.opened;
    this.show();
    void this.load(true);
    void this.watch(n);
    return {};
  }

  close() {
    this.opened++;
    return super.close();
  }

  retranslate() {
    this.message = "";
    super.retranslate();
  }

  refresh() {
    if (this.root && !this.busy) void this.load();
  }

  private async load(first = false) {
    const n = this.opened;
    const before = JSON.stringify([this.status, this.profile]);
    try {
      const status = await this.host.rpc.execute<Status>("pnc.status", {});
      const l = await this.host.rpc.execute<{ profiles: Pointer[]; selected: string | null }>("machine.list", {});
      if (n !== this.opened) return;
      this.status = status;
      this.profile = l.profiles.find((p) => p.name === (this.host.scene?.device?.name ?? l.selected)) ?? null;
    } catch (e) {
      this.error = String((e as Error).message ?? e);
    }
    if (first) {
      const [x, y] = this.profile?.pointer_offset ?? [0, 0];
      this.pointer = { x: local(x), y: local(y), on: this.profile?.pointer_on ?? "", off: this.profile?.pointer_off ?? "" };
    } else if (before === JSON.stringify([this.status, this.profile])) return;
    this.render();
  }

  /** Pozycja głowicy, dopóki okno jest otwarte. */
  private async watch(n: number) {
    while (n === this.opened && this.root) {
      let head: Point | null = null;
      try {
        head = (await this.host.rpc.execute<{ head: Point | null }>("machine.status", {})).head;
      } catch {
        // brak połączonej maszyny
      }
      if (n !== this.opened) return;
      const change = !head !== !this.head;
      this.head = head;
      this.headLine.textContent = head ? t("pnc-head", { x: local(head[0]), y: local(head[1]) }) : t("pnc-no-machine");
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
      // obrys zadania na kanwie i wskaźnik korekty
      await this.host.refresh();
    }
    this.render();
  }

  private async apply() {
    await this.act("pnc.apply", { mode: this.mode }, () => t("pnc-applied"));
    this.box?.querySelector('[data-testid="pnc-result"]')?.scrollIntoView({ block: "nearest" });
  }

  private guard(f: () => unknown) {
    try {
      f();
    } catch (e) {
      this.error = (e as Error).message;
      this.render();
    }
  }

  private need(id: "size" | "margin", text: string) {
    const v = this.number(id, text);
    return v === null ? {} : { [id]: v };
  }

  private async savePath() {
    const path = await fileDialog(this.host, { title: t("pnc-marks-save"), action: t("cam-png-do"), save: true, name: "znaczniki.svg", command: "pnc.marks_save", types: [{ label: "SVG", ext: ["svg"] }] });
    if (!this.root) return;
    this.host.modal = true;
    if (path) await this.act("pnc.marks_save", { path }, () => t("pnc-saved"));
  }

  private detect(source: "camera" | "overlay") {
    const height = this.number("height", this.height);
    void this.act<{ found: number[]; missing: number[]; ambiguous: boolean }>("pnc.detect", { source, ...(height === null ? {} : { height }) }, (r) =>
      [t("pnc-found", { found: r.found.length, all: r.found.length + r.missing.length }), r.ambiguous ? t("pnc-ambiguous") : ""].join(" ").trim());
  }

  private savePointer() {
    const p = this.pointer;
    const offset = [this.number("off-x", p.x) ?? 0, this.number("off-y", p.y) ?? 0];
    void this.act("machine.profile_save", { profile: { ...this.profile, pointer_offset: offset, pointer_on: p.on.trim(), pointer_off: p.off.trim() } }, () => t("pnc-pointer-saved"));
  }

  // ---------- widok ----------

  private row(m: Mark, i: number): HTMLElement {
    const small = (id: string, command: string, params: object, o: { disabled?: boolean } = {}) =>
      h("button", { type: "button", "data-testid": `pnc-${id}-${i}`, "data-command": command, title: t(`pnc-${id}.title`), disabled: this.busy || o.disabled, onclick: () => void this.act(command, { mark: m.mark, ...params }) }, t(`pnc-${id}`));
    return h("tr", { "data-testid": `pnc-mark-${i}` },
      h("th", { scope: "row" }, m.tag ?? String(i + 1)),
      h("td", {}, at(m.design)),
      h("td", { class: m.measured ? "" : "muted" }, m.measured ? at(m.measured) : t("pnc-not-measured"), m.via ? h("small", {}, ` ${t(`pnc-via-${m.via}`)}`) : null),
      h("td", { class: (m.error ?? 0) > 0.5 ? "cam-warn" : "" }, m.error === null || !this.status.active || this.status.active.max === null ? "–" : local(m.error)),
      h("td", { class: "pnc-actions" },
        ...(this.head
          ? [small("go", "pnc.go", {}), small("set", "pnc.measure", { from: "head" }), small("go-red", "pnc.go", { pointer: true }), small("set-red", "pnc.measure", { from: "pointer" })]
          : []),
        small("forget", "pnc.forget", {}, { disabled: !m.measured })));
  }

  private jog(): HTMLElement {
    if (!this.head) return h("p", { class: "muted" }, this.headLine);
    const go = (id: string, axis: "x" | "y", sign: number, label: string) =>
      h("button", {
        type: "button", class: `pnc-${id}`, "data-testid": `pnc-jog-${id}`, "data-command": "device.jog", title: t("pnc-jog.title", { dir: label }), "aria-label": t("pnc-jog.title", { dir: label }), disabled: !this.head,
        onclick: () => {
          this.host.commandLog.push("device.jog");
          this.host.rpc.execute("device.jog", { axis, distance: sign * Number(this.step) }).catch((e) => {
            this.error = String(e.message ?? e);
            this.render();
          });
        },
      }, label);
    return h("div", { class: "pnc-jog" },
      h("div", { class: "pnc-pad" }, go("up", "y", 1, "↑"), go("left", "x", -1, "←"), go("right", "x", 1, "→"), go("down", "y", -1, "↓")),
      h("div", { class: "pnc-side" },
        this.headLine,
        this.select("step", "device.jog", this.step, STEPS.map((v) => ({ value: v, label: `${local(Number(v), 1)} mm` })), (v) => (this.step = v)),
        h("div", { class: "row" },
          this.button("stop", "device.jog_cancel", () => void this.act("device.jog_cancel", {}), { disabled: !this.head }),
          this.button("red-on", "pnc.pointer", () => void this.act("pnc.pointer", { on: true }), { disabled: !this.head }),
          this.button("red-off", "pnc.pointer", () => void this.act("pnc.pointer", { on: false }), { disabled: !this.head }))));
  }

  private pointerBox(): HTMLElement {
    const p = this.pointer;
    const box = h("details", { class: "pnc-pointer", open: this.pointerOpen },
      h("summary", { "data-testid": "pnc-pointer-box" }, t("pnc-pointer")),
      h("p", { class: "muted" }, t("pnc-pointer-hint")),
      h("div", { class: "cam-three" },
        this.text("off-x", "machine.profile_save", p.x, (v) => (p.x = v), { decimal: true, unit: "mm" }),
        this.text("off-y", "machine.profile_save", p.y, (v) => (p.y = v), { decimal: true, unit: "mm" })),
      h("div", { class: "cam-three" },
        this.text("on-code", "machine.profile_save", p.on, (v) => (p.on = v), { placeholder: "M8" }),
        this.text("off-code", "machine.profile_save", p.off, (v) => (p.off = v), { placeholder: "M9" })),
      h("div", { class: "row" }, this.button("pointer-save", "machine.profile_save", () => this.guard(() => this.savePointer()), { disabled: !this.profile })));
    box.addEventListener("toggle", () => (this.pointerOpen = box.open));
    return box;
  }

  protected view(): (Node | string)[] {
    const { marks, active } = this.status;
    const measured = marks.filter((m) => m.measured).length;
    const a = this.add;
    return [
      h("div", { class: "pnc-body", "data-scroll": "body" },
        h("fieldset", { class: "td-group" }, h("legend", {}, t("pnc-step-marks")),
          h("p", { class: "muted" }, t("pnc-marks-hint")),
          h("div", { class: "pnc-fields" },
            this.select("count", "pnc.marks_add", a.count, ["2", "3", "4"], (v) => (a.count = v)),
            this.select("kind", "pnc.marks_add", a.kind, ["tag", "cross", "dot"], (v) => (a.kind = v)),
            this.text("size", "pnc.marks_add", a.size, (v) => (a.size = v), { decimal: true, unit: "mm" }),
            this.text("margin", "pnc.marks_add", a.margin, (v) => (a.margin = v), { decimal: true, unit: "mm" })),
          h("div", { class: "row" },
            this.button("add", "pnc.marks_add", () => this.guard(() => void this.act("pnc.marks_add", { count: Number(a.count), kind: a.kind, ...this.need("size", a.size), ...this.need("margin", a.margin) }, () => t("pnc-added"))), { cls: marks.length ? "" : "primary" }),
            this.button("use", "pnc.mark_use", () => void this.act("pnc.mark_use", { on: true }), { disabled: !this.host.scene?.selection.length }),
            this.button("marks-save", "pnc.marks_save", () => void this.savePath(), { disabled: !marks.length }))),
        h("fieldset", { class: "td-group" }, h("legend", {}, t("pnc-step-measure")),
          marks.length
            ? h("table", { class: "pnc-marks", "data-testid": "pnc-marks" },
              h("thead", {}, h("tr", {}, ...["mark", "design", "measured", "error", "actions"].map((k) => h("th", { scope: "col" }, t(`pnc-col-${k}`))))),
              h("tbody", {}, ...marks.map((m, i) => this.row(m, i))))
            : h("p", { class: "muted", "data-testid": "pnc-none" }, t("pnc-none")),
          this.jog(),
          h("div", { class: "row" },
            this.text("height", "pnc.detect", this.height, (v) => (this.height = v), { decimal: true, unit: "mm", placeholder: "0" }),
            this.button("detect", "pnc.detect", () => this.guard(() => this.detect("camera")), { disabled: !marks.length }),
            this.button("detect-overlay", "pnc.detect", () => this.guard(() => this.detect("overlay")), { disabled: !marks.length || !this.host.scene?.camera_overlay })),
          this.pointerBox()),
        h("fieldset", { class: "td-group" }, h("legend", {}, t("pnc-step-apply")),
          h("div", { class: "row" },
            this.select("mode", "pnc.apply", this.mode, ["auto", "rigid", "similarity", "affine"], (v) => (this.mode = v)),
            this.button("apply", "pnc.apply", () => void this.apply(), { cls: "primary", disabled: measured < 2 }),
            this.button("clear", "pnc.clear", () => void this.act("pnc.clear", {}), { disabled: !active })),
          active ? describe(active) : h("p", { class: "muted", "data-testid": "pnc-inactive" }, t("pnc-inactive")))),
      this.errorLine(),
      h("p", { class: "muted mat-message", role: "status", "data-testid": "pnc-message" }, this.message),
      h("div", { class: "row" }, h("span", { class: "muted grow" }, t("pnc-safety")), this.button("close", "pnc.close", () => this.host.exec("pnc.close"))),
    ];
  }
}