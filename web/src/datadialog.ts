// Okno „Dane zmienne” (M4.5, ADR 0020 §3–4): bieżący rekord, pola, pliki CSV i XLSX,
// obiekty z danymi, scalanie na arkuszu i przyrost po zadaniu. Każda zmiana to polecenie `data.*`.

import { h } from "./dom";
import { fileDialog } from "./filedialog";
import { t } from "./i18n";
import { ToolDialog, ToolDialogHost } from "./tooldialog";

type Field =
  | { kind: "serial"; start: number; step: number; end?: number | null; digits: number; radix: number; wrap: boolean }
  | { kind: "date"; format: string; days: number; months: number };

interface Source {
  name: string;
  path: string;
  sheet: string | null;
  header: boolean;
  rows: number;
  columns: { name: string; value: string | null }[];
}

interface Bound {
  id: number;
  type: string;
  template: string;
  offset: number;
  skip_empty_lines: boolean;
  value: string | null;
  ended: boolean;
  problem: string | null;
}

interface DataInfo {
  record: number;
  total: number | null;
  auto_advance: boolean;
  advance: number | null;
  records_per_job: number;
  fields: { name: string; field: Field; value: string | null }[];
  sources: Source[];
  objects: Bound[];
}

const TEXTS = ["name", "start", "step", "end", "digits", "format", "days", "months", "count", "columns", "dx", "dy", "template", "record", "offset", "advance"] as const;
type Key = (typeof TEXTS)[number];

const BLANK: Record<Key, string> = {
  name: "nr", start: "1", step: "1", end: "", digits: "4", format: "%d.%m.%Y", days: "0", months: "0",
  count: "", columns: "", dx: "", dy: "", template: "", record: "", offset: "0", advance: "",
};

export class DataDialog extends ToolDialog {
  private info: DataInfo | null = null;
  private v: Record<Key, string> = { ...BLANK };
  private kind: Field["kind"] = "serial";
  private radix = "10";
  private wrap = false;
  private message = "";
  /** Arkusze wczytanych plików XLSX. */
  private sheets = new Map<string, string[]>();
  /** Zaznaczenie, dla którego pokazane jest przesunięcie. */
  private shownFor = "";

  constructor(host: ToolDialogHost) {
    super(host, "data", "datadlg", "data.close");
  }

  open() {
    this.message = "";
    this.shownFor = "";
    this.v = { ...BLANK };
    this.kind = "serial";
    this.radix = "10";
    this.wrap = false;
    this.info = null;
    this.show();
    void this.load();
    return {};
  }

  refresh() {
    if (this.root && !this.busy) void this.load();
  }

  private async load() {
    try {
      const info = await this.host.rpc.execute<DataInfo>("data.info");
      if (!this.root) return;
      this.take(info);
    } catch (e) {
      this.error = String((e as Error).message ?? e);
    }
    this.render();
  }

  private take(info: DataInfo) {
    // wpisywany numer rekordu zostaje, dopóki rekord się nie zmieni
    if (info.record !== this.info?.record) this.v.record = "";
    // nowy formularz nie może po cichu nadpisać istniejącego pola
    if (!this.info && info.fields.some((f) => f.name === this.v.name)) this.v.name = "";
    this.info = info;
  }

  private async act(id: string, params: object = {}): Promise<unknown> {
    this.message = "";
    const r = await this.call<object>(id, params);
    if (r) {
      await this.host.refresh();
      await this.load();
    }
    this.render();
    return r;
  }

  /** Liczba z pola; błąd trafia do okna. */
  private numbers<T extends Record<string, Key>>(keys: T): { [K in keyof T]: number | null } | null {
    try {
      return Object.fromEntries(Object.entries(keys).map(([p, k]) => [p, this.number(k, this.v[k])])) as { [K in keyof T]: number | null };
    } catch (e) {
      this.error = (e as Error).message;
      this.render();
      return null;
    }
  }

  // ---------- pola ----------

  private edit(name: string, f: Field) {
    this.v.name = name;
    this.kind = f.kind;
    if (f.kind === "serial") {
      Object.assign(this.v, { start: String(f.start), step: String(f.step), end: f.end === null || f.end === undefined ? "" : String(f.end), digits: String(f.digits) });
      this.radix = String(f.radix);
      this.wrap = f.wrap;
    } else {
      Object.assign(this.v, { format: f.format, days: String(f.days), months: String(f.months) });
    }
    this.render();
  }

  private async saveField() {
    let field: object;
    if (this.kind === "serial") {
      const n = this.numbers({ start: "start", step: "step", end: "end", digits: "digits" });
      if (!n) return;
      field = { kind: "serial", start: n.start ?? 1, step: n.step ?? 1, end: n.end, digits: n.digits ?? 0, radix: Number(this.radix), wrap: this.wrap };
    } else {
      const n = this.numbers({ days: "days", months: "months" });
      if (!n) return;
      field = { kind: "date", format: this.v.format, days: n.days ?? 0, months: n.months ?? 0 };
    }
    await this.act("data.field_set", { name: this.v.name, field });
  }

  // ---------- pliki ----------

  private async addFile() {
    const path = await fileDialog(this.host, {
      title: t("data-add-file"), action: t("file-do-open"), save: false, command: "data.source_add",
      types: [{ label: t("data-file-type"), ext: ["csv", "xlsx", "txt", "tsv"] }],
    });
    if (!this.root) return;
    this.host.modal = true;
    if (path) await this.source({ path });
  }

  private async source(params: object) {
    const r = (await this.act("data.source_add", params)) as { name: string; sheets: string[] } | undefined;
    if (!r) return;
    this.sheets.set(r.name, r.sheets);
    this.render();
  }

  // ---------- obiekty ----------

  private selected(): number[] {
    return this.host.scene?.selection ?? [];
  }

  private async bind() {
    const n = this.numbers({ offset: "offset" });
    if (n) await this.act("data.bind", { ids: this.selected(), variable: true, offset: n.offset ?? 0 });
  }

  private async merge() {
    const n = this.numbers({ count: "count", columns: "columns", dx: "dx", dy: "dy" });
    if (!n) return;
    const r = (await this.act("data.merge", n)) as { ids: number[] } | undefined;
    if (r) this.message = t("data-merged", { n: this.info?.records_per_job ?? 1 });
    this.render();
  }

  private async image() {
    const [w, ht] = this.host.scene?.workspace ?? [100, 100];
    const r = (await this.act("data.image", { template: this.v.template, x: w / 4, y: ht / 4 })) as { problem: string | null } | undefined;
    if (r) this.message = r.problem ?? t("data-image-done");
    this.render();
  }

  // ---------- widok ----------

  private row(key: string, command: string, testid: string, onclick: () => void) {
    return h("button", { type: "button", "data-testid": testid, "data-command": command, title: t(`${key}.title`), disabled: this.busy, onclick }, t(key));
  }

  private value(v: string | null) {
    return h("span", { class: v === null ? "muted" : "data-value" }, v ?? t("data-ended"));
  }

  private fields(i: DataInfo): Node[] {
    return i.fields.map((f) => h("li", { "data-testid": `data-field-${f.name}` }, h("code", {}, `{${f.name}}`), this.value(f.value), h("span", { class: "grow" }),
      this.row("data-edit", "data.field_set", `data-edit-${f.name}`, () => this.edit(f.name, f.field)),
      this.row("data-remove", "data.field_remove", `data-remove-${f.name}`, () => void this.act("data.field_remove", { name: f.name }))));
  }

  private sourceView(s: Source): Node {
    const again = { path: s.path, name: s.name, header: s.header, sheet: s.sheet };
    const sheets = this.sheets.get(s.name) ?? [];
    const header = h("input", { type: "checkbox", "data-testid": `data-header-${s.name}`, "data-command": "data.source_add", title: t("data-header.title"), checked: s.header });
    header.addEventListener("change", () => void this.source({ ...again, header: header.checked }));
    const sheet = h("select", { "data-testid": `data-sheet-${s.name}`, "data-command": "data.source_add", title: t("data-sheet.title"), "aria-label": t("data-sheet") },
      ...sheets.map((n) => h("option", { value: n, selected: n === s.sheet }, n)));
    sheet.addEventListener("change", () => void this.source({ ...again, sheet: sheet.value }));
    return h("div", { class: "data-source", "data-testid": `data-source-${s.name}` },
      h("div", { class: "row wrap" }, h("strong", {}, s.name), h("span", { class: "muted" }, t("data-rows", { n: s.rows })), h("span", { class: "grow" }),
        sheets.length > 1 ? sheet : null,
        h("label", { class: "td-check" }, header, t("data-header")),
        this.row("data-reload", "data.source_reload", `data-reload-${s.name}`, () => void this.act("data.source_reload", { name: s.name })),
        this.row("data-remove", "data.source_remove", `data-drop-${s.name}`, () => void this.act("data.source_remove", { name: s.name }))),
      h("ul", { class: "data-list" }, ...s.columns.map((c) => h("li", {}, h("code", {}, `{${c.name}}`), this.value(c.value)))));
  }

  private object(o: Bound): Node {
    const skip = h("input", { type: "checkbox", "data-testid": `data-skip-${o.id}`, "data-command": "data.bind", title: t("data-skip.title"), checked: o.skip_empty_lines });
    skip.addEventListener("change", () => void this.act("data.bind", { ids: [o.id], skip_empty_lines: skip.checked }));
    return h("li", { "data-testid": `data-object-${o.id}` },
      h("code", {}, o.template.replace(/\n/g, " ⏎ ")),
      o.offset ? h("span", { class: "muted" }, `+${o.offset}`) : null,
      o.problem ? h("span", { class: "error" }, o.problem) : this.value(o.value),
      o.type === "text" && o.template.includes("\n") ? h("label", { class: "td-check" }, skip, t("data-skip")) : null);
  }

  protected view(): (Node | string)[] {
    const i = this.info;
    if (!i) return [this.errorLine()];
    const text = (k: Key, command: string, o: { decimal?: boolean; unit?: string; placeholder?: string } = {}) => this.text(k, command, this.v[k], (x) => (this.v[k] = x), { decimal: true, ...o });
    const sel = this.selected();
    const bound = i.objects.filter((o) => sel.includes(o.id));
    const key = JSON.stringify(bound.map((o) => [o.id, o.offset]));
    if (key !== this.shownFor) {
      this.shownFor = key;
      this.v.offset = String(bound[0]?.offset ?? 0);
    }
    const go = (params: object) => void this.act("data.record", params);
    const record = text("record", "data.record", { placeholder: String(i.record) });
    record.addEventListener("keydown", (e) => {
      if (e.key !== "Enter") return;
      const n = this.numbers({ record: "record" });
      if (n?.record) go({ record: n.record });
    });
    const advance = text("advance", "data.settings", { placeholder: i.advance === null ? String(i.records_per_job) : String(i.advance) });
    advance.addEventListener("change", () => {
      const n = this.numbers({ advance: "advance" });
      if (n) void this.act("data.settings", { advance: n.advance });
    });
    const shown = i.objects.slice(0, 50);
    return [
      h("div", { class: "row wrap data-record" },
        this.button("prev", "data.record", () => go({ step: -1 }), { disabled: i.record <= 1 }),
        h("strong", { "data-testid": "data-current" }, i.total === null ? t("data-current", { n: i.record }) : t("data-current-of", { n: i.record, total: i.total })),
        this.button("next", "data.record", () => go({ step: 1 })),
        this.button("first", "data.record", () => go({ record: 1 }), { disabled: i.record === 1 }),
        record),
      h("div", { class: "data-body", "data-scroll": "data-body" },
        h("div", { class: "data-column" },
          h("fieldset", { class: "td-group" }, h("legend", {}, t("data-group-fields")),
            h("p", { class: "muted" }, t("data-help")),
            h("ul", { class: "data-list" }, ...this.fields(i)),
            text("name", "data.field_set", { decimal: false }),
            this.select("kind", "data.field_set", this.kind, ["serial", "date"], (x) => {
              this.kind = x as Field["kind"];
              this.render();
            }),
            ...(this.kind === "serial"
              ? [text("start", "data.field_set"), text("step", "data.field_set"), text("end", "data.field_set", { placeholder: t("data-no-end") }), text("digits", "data.field_set"),
                this.select("radix", "data.field_set", this.radix, ["10", "16", "36"], (x) => (this.radix = x)),
                this.check("wrap", "data.field_set", this.wrap, (x) => (this.wrap = x))]
              : [text("format", "data.field_set", { decimal: false }), h("p", { class: "muted" }, t("data-format-help")), text("days", "data.field_set"), text("months", "data.field_set")]),
            h("div", { class: "row" }, this.button("save-field", "data.field_set", () => void this.saveField()))),
          h("fieldset", { class: "td-group" }, h("legend", {}, t("data-group-job")),
            this.check("auto", "data.settings", i.auto_advance, (x) => void this.act("data.settings", { auto_advance: x })),
            advance, h("p", { class: "muted" }, t("data-job-help", { n: i.records_per_job })))),
        h("div", { class: "data-column" },
          h("fieldset", { class: "td-group" }, h("legend", {}, t("data-group-files")),
            ...i.sources.map((s) => this.sourceView(s)),
            h("div", { class: "row" }, this.button("add-file", "data.source_add", () => void this.addFile()))),
          h("fieldset", { class: "td-group" }, h("legend", {}, t("data-group-objects")),
            i.objects.length ? h("ul", { class: "data-list" }, ...shown.map((o) => this.object(o))) : h("p", { class: "muted" }, t("data-no-objects")),
            i.objects.length > shown.length ? h("p", { class: "muted" }, t("data-more-objects", { n: i.objects.length - shown.length })) : null,
            text("offset", "data.bind"),
            h("div", { class: "row wrap" },
              this.button("bind", "data.bind", () => void this.bind(), { disabled: !sel.length }),
              this.button("unbind", "data.bind", () => void this.act("data.bind", { ids: bound.map((o) => o.id), variable: false }), { disabled: !bound.length })),
            text("template", "data.image", { decimal: false, placeholder: "{Logo}" }),
            h("div", { class: "row" }, this.button("image", "data.image", () => void this.image(), { disabled: false }))),
          h("fieldset", { class: "td-group" }, h("legend", {}, t("data-group-merge")),
            h("p", { class: "muted" }, t("data-merge-help")),
            text("count", "data.merge", { placeholder: t("data-fit") }), text("columns", "data.merge", { placeholder: t("data-fit") }),
            text("dx", "data.merge", { unit: "mm", placeholder: t("data-fit") }), text("dy", "data.merge", { unit: "mm", placeholder: t("data-fit") }),
            h("div", { class: "row" }, this.button("merge", "data.merge", () => void this.merge(), { disabled: !sel.length }))))),
      this.errorLine(),
      h("p", { class: "img-message", role: "status", "data-testid": "data-message" }, this.message),
      h("div", { class: "row" }, h("span", { class: "grow" }), this.button("close", "data.close", () => this.host.exec("data.close"))),
    ];
  }
}
