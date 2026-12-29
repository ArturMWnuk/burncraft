// Okno „Materiał” (REQ-12-024, 026, ADR 0023): arkusze rozpoznane na obrazie stołu, wcześniej
// wycięte miejsca, śledzenie położenia i dopasowanie zadania.

import { h } from "./dom";
import { t } from "./i18n";
import { describe, local, Status } from "./pncdialog";
import { ToolDialog, ToolDialogHost } from "./tooldialog";

type Point = [number, number];

interface Sheet {
  outline: Point[];
  holes: Point[][];
  area: number;
  rect: { corners: Point[]; size: Point; angle: number };
  rectangular: boolean;
  clipped: boolean;
}

/** Przerwa między pomiarami podczas śledzenia, ms. */
const GAP = 1000;

export class StockDialog extends ToolDialog {
  private sheets: Sheet[] = [];
  private outside: number[] | null = null;
  private status: Status = { marks: [], active: null };
  private opened = 0;
  private message = "";
  private reference = false;
  private emptyBed = false;
  private following = false;
  private opts = { height: "", min_area: "", min_hole: "", smooth: "" };

  constructor(host: ToolDialogHost) {
    super(host, "stock", "stock", "stock.close");
  }

  open() {
    this.message = "";
    this.opened++;
    this.show();
    void this.load();
    return {};
  }

  close() {
    this.opened++;
    this.following = false;
    return super.close();
  }

  retranslate() {
    this.message = "";
    super.retranslate();
  }

  refresh() {
    if (this.root && !this.busy && !this.following) void this.load();
  }

  private async load() {
    try {
      this.status = await this.host.rpc.execute<Status>("pnc.status", {});
    } catch (e) {
      this.error = String((e as Error).message ?? e);
    }
    this.render();
  }

  private async act<T>(id: string, params: unknown, done?: (r: T) => string) {
    this.message = "";
    const r = await this.call<T>(id, params);
    if (r !== undefined) {
      this.message = done?.(r) ?? "";
      await this.verify();
      await this.host.refresh();
      await this.load();
    }
    this.render();
  }

  /** Obiekty poza materiałem; przy braku arkusza nie ma czego sprawdzać. */
  private async verify() {
    if (!this.sheets.length) return void (this.outside = null);
    try {
      this.host.commandLog.push("stock.check");
      this.outside = (await this.host.rpc.execute<{ outside: number[] }>("stock.check", {})).outside;
    } catch {
      this.outside = null;
    }
  }

  private guard(f: () => unknown) {
    try {
      f();
    } catch (e) {
      this.error = (e as Error).message;
      this.render();
    }
  }

  private numbers(...ids: (keyof StockDialog["opts"])[]) {
    const out: Record<string, number> = {};
    for (const id of ids) {
      const v = this.number(id, this.opts[id]);
      if (v !== null) out[id] = v;
    }
    return out;
  }

  private detect(source: "camera" | "overlay") {
    const p = { source, ...this.numbers("height", "min_area", "min_hole", "smooth") };
    void this.act<{ sheets: Sheet[]; empty_bed: boolean }>("stock.detect", p, (r) => {
      this.sheets = r.sheets;
      this.emptyBed = r.empty_bed;
      return t("stock-found", { n: r.sheets.length, holes: r.sheets.reduce((s, k) => s + k.holes.length, 0) });
    });
  }

  private taken = (r: { sheet: Sheet; ambiguous: boolean }) => {
    this.sheets = [r.sheet];
    return r.ambiguous ? t("stock-ambiguous") : "";
  };

  private follow(to: "reference" | "corner") {
    void this.act("stock.follow", { to, ...this.numbers("height") }, this.taken);
  }

  /** Śledzenie: kolejne pomiary, dopóki okno jest otwarte. */
  private async track() {
    const n = this.opened;
    const params = { to: "reference", ...this.numbers("height") };
    this.following = true;
    this.message = this.error = "";
    this.render();
    while (this.following && n === this.opened) {
      try {
        this.host.commandLog.push("stock.follow");
        const r = await this.host.rpc.execute<{ sheet: Sheet; ambiguous: boolean; status: Status }>("stock.follow", params);
        if (n !== this.opened) return;
        this.message = this.taken(r);
        this.status = r.status;
        this.error = "";
        await this.verify();
        await this.host.refresh();
      } catch (e) {
        // arkusz zasłonięty albo wyjęty: ostatnia korekta zostaje
        this.error = String((e as Error).message ?? e);
      }
      if (n !== this.opened) return;
      this.render();
      await new Promise((r) => setTimeout(r, GAP));
    }
  }

  // ---------- widok ----------

  private stage(): HTMLElement {
    const s = this.host.scene;
    const [w, hgt] = s?.workspace ?? [400, 400];
    const ring = (p: Point[]) => `M${p.map((q) => `${q[0]} ${q[1]}`).join("L")}Z`;
    const m = s?.correction?.matrix ?? [1, 0, 0, 1, 0, 0];
    const out = new Set(this.outside ?? []);
    const art = (s?.objects ?? []).filter((o) => o.visible && !o.helper).map((o) => {
      const d = o.polylines.map((p, i) => {
        const q: string[] = [];
        for (let k = 0; k + 1 < p.length; k += 2) q.push(`${p[k]} ${p[k + 1]}`);
        return q.length ? `M${q.join("L")}${o.closed[i] ? "Z" : ""}` : "";
      }).join("");
      return `<path class="art${out.has(o.id) ? " out" : ""}" d="${d}"/>`;
    });
    const sheets = this.sheets.map((k) => `<path class="sheet" fill-rule="evenodd" d="${[k.outline, ...k.holes].map(ring).join("")}"/>${k.holes.map((x) => `<path class="hole" d="${ring(x)}"/>`).join("")}`);
    const box = h("div", { class: "stock-stage", "data-testid": "stock-stage", role: "img", "aria-label": t("stock-stage") });
    // same liczby ze sceny i z rozpoznania, bez tekstu użytkownika
    box.innerHTML = `<svg viewBox="0 0 ${w} ${hgt}"><g transform="matrix(1 0 0 -1 0 ${hgt})"><rect class="bed" width="${w}" height="${hgt}"/>${sheets.join("")}<g transform="matrix(${m.join(" ")})">${art.join("")}</g></g></svg>`;
    return box;
  }

  private card(k: Sheet, i: number): HTMLElement {
    const [a, b] = k.rect.size;
    return h("li", { "data-testid": `stock-sheet-${i}` },
      t("stock-sheet", { w: local(a, 1), h: local(b, 1), angle: local(k.rect.angle, 1), area: local(k.area / 100, 1) }),
      k.holes.length ? ` ${t("stock-holes", { n: k.holes.length })}` : "",
      k.clipped ? h("span", { class: "cam-warn" }, ` ${t("stock-clipped")}`) : null);
  }

  protected view(): (Node | string)[] {
    const o = this.opts;
    const any = this.sheets.length > 0;
    const live = this.following;
    const { active } = this.status;
    const field = (id: keyof StockDialog["opts"], unit: string, placeholder: string) =>
      this.text(id, "stock.detect", o[id], (v) => (o[id] = v), { decimal: true, unit, placeholder });
    return [
      h("div", { class: "stock-body" },
        this.stage(),
        h("div", { class: "cam-panel", "data-scroll": "panel" },
          h("fieldset", { class: "td-group" }, h("legend", {}, t("stock-step-find")),
            h("p", { class: "muted" }, t("stock-hint")),
            h("div", { class: "pnc-fields" }, field("height", "mm", "0"), field("smooth", "mm", "1"), field("min_area", "mm²", "400"), field("min_hole", "mm²", "25")),
            h("div", { class: "row" },
              this.button("detect", "stock.detect", () => this.guard(() => this.detect("camera")), { cls: any ? "" : "primary", disabled: live }),
              this.button("detect-overlay", "stock.detect", () => this.guard(() => this.detect("overlay")), { disabled: live || !this.host.scene?.camera_overlay })),
            h("div", { class: "row" },
              this.button("empty", "stock.empty", () => void this.act("stock.empty", {}, () => {
                this.emptyBed = true;
                return t("stock-empty-done");
              }), { disabled: live }),
              this.button("empty-clear", "stock.empty", () => void this.act("stock.empty", { clear: true }, () => {
                this.emptyBed = false;
                return t("stock-empty-cleared");
              }), { disabled: live || !this.emptyBed })),
            any ? h("ul", { class: "stock-list", "data-testid": "stock-list" }, ...this.sheets.map((k, i) => this.card(k, i))) : null,
            this.outside === null ? null
              : h("p", { class: this.outside.length ? "cam-warn" : "", "data-testid": "stock-fits" }, this.outside.length ? t("stock-outside", { n: this.outside.length }) : t("stock-fits")),
            h("div", { class: "row" }, this.button("add", "stock.add", () => void this.act("stock.add", {}, () => t("stock-added")), { disabled: !any || live }))),
          h("fieldset", { class: "td-group" }, h("legend", {}, t("stock-step-follow")),
            h("p", { class: "muted" }, t("stock-follow-hint")),
            h("div", { class: "row" },
              this.button("reference", "stock.reference", () => void this.act("stock.reference", {}, () => {
                this.reference = true;
                return t("stock-reference-done");
              }), { disabled: !any || live }),
              this.button("follow", "stock.follow", () => this.guard(() => this.follow("reference")), { cls: this.reference ? "primary" : "", disabled: live })),
            this.tracking(live),
            h("div", { class: "row" },
              this.button("corner", "stock.follow", () => this.guard(() => this.follow("corner")), { disabled: live }),
              this.button("clear", "pnc.clear", () => void this.act("pnc.clear", {}), { disabled: !active || live })),
            active ? describe(active) : h("p", { class: "muted" }, t("pnc-inactive"))))),
      this.errorLine(),
      h("p", { class: "muted mat-message", role: "status", "data-testid": "stock-message" }, this.message),
      h("div", { class: "row" }, h("span", { class: "muted grow" }, t("pnc-safety")), this.button("close", "stock.close", () => this.host.exec("stock.close"))),
    ];
  }

  private tracking(live: boolean) {
    return this.check("track", "stock.follow", live, (v) => {
      if (v) return this.guard(() => void this.track());
      this.following = false;
      this.render();
    });
  }
}