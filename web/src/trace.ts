// Okno „Trasowanie” (M4.3, ADR 0018 §3): obraz na ścieżki z podglądem `image.trace_preview`
// i trasowanie listy plików (`image.trace_files`, REQ-06-039).

import { h, num } from "./dom";
import { fileDialog } from "./filedialog";
import { getLang, t } from "./i18n";
import { IMAGE_EXT } from "./images";
import type { SceneObject } from "./scene";
import { ToolDialog, ToolDialogHost } from "./tooldialog";

const NUMBERS = ["threshold", "cutoff", "smoothness", "optimize", "ignore"] as const;
const UNITS: Partial<Record<(typeof NUMBERS)[number], string>> = { smoothness: "%", optimize: "px", ignore: "px²" };
const NS = "http://www.w3.org/2000/svg";

interface Result {
  contours: number;
  nodes: number;
  warnings: string[];
}

interface FileRow {
  path: string;
  error?: string;
  done?: boolean;
}

const nameOf = (p: string) => p.replace(/^.*[\\/]/, "");
const folderOf = (p: string) => p.slice(0, p.length - nameOf(p).length) || ".";

export class TraceDialog extends ToolDialog {
  private values: Record<string, string> = { threshold: "128", cutoff: "0", smoothness: "50", optimize: "", ignore: "2" };
  private centerline = false;
  private sketch = false;
  private keep = true;
  private layer = "";
  private format = "svg";
  private files: FileRow[] = [];
  private message = "";
  /** Ostatni wynik podglądu. */
  private found: Result | null = null;
  private timer = 0;
  private asked = 0;
  private picture = document.createElementNS(NS, "svg");

  constructor(host: ToolDialogHost) {
    super(host, "trc", "trace", "trace.close");
    this.picture.setAttribute("class", "trc-picture");
    this.picture.setAttribute("role", "img");
  }

  open() {
    this.values.optimize ||= getLang() === "pl" ? "0,5" : "0.5";
    this.message = "";
    this.found = null;
    this.show();
    void this.preview();
    return {};
  }

  close() {
    clearTimeout(this.timer);
    this.asked++;
    return super.close();
  }

  refresh() {
    if (!this.root) return;
    if (!this.busy) this.render();
    this.later();
  }

  /** Zaznaczony obraz, a bez zaznaczenia pierwszy w projekcie. */
  private image(): SceneObject | undefined {
    const all = (this.host.scene?.objects ?? []).filter((o) => o.type === "image");
    const sel = new Set(this.host.scene?.selection ?? []);
    return all.find((o) => sel.has(o.id)) ?? all[0];
  }

  private options() {
    const o: Record<string, number | boolean> = { centerline: this.centerline, sketch: this.sketch };
    for (const k of NUMBERS) {
      const v = this.number(k, this.values[k].replace(",", "."));
      if (v !== null) o[k] = v;
    }
    return o;
  }

  private later() {
    clearTimeout(this.timer);
    this.timer = window.setTimeout(() => void this.preview(), 200);
  }

  /** Wynik bez zmiany projektu; starsza odpowiedź nie zastępuje nowszej. */
  private async preview() {
    const o = this.image();
    const n = ++this.asked;
    if (!o || !this.root) return;
    let error = "";
    try {
      const r = await this.host.rpc.execute<Result & { size: [number, number]; d: string; png: string }>("image.trace_preview", { id: o.id, options: this.options() });
      if (n !== this.asked) return;
      const [w, ht] = r.size;
      this.picture.setAttribute("viewBox", `0 0 ${w} ${ht}`);
      const img = document.createElementNS(NS, "image");
      for (const [k, v] of Object.entries({ href: `data:image/png;base64,${r.png}`, width: w, height: ht, opacity: 0.45 })) img.setAttribute(k, String(v));
      const path = document.createElementNS(NS, "path");
      path.setAttribute("d", r.d);
      this.picture.replaceChildren(img, path);
      this.found = r;
    } catch (e) {
      if (n !== this.asked) return;
      error = String((e as Error).message ?? e);
      this.found = null;
    }
    this.put("trc-info", this.info());
    this.error = error;
    this.put("trc-error", error);
  }

  private info(): string {
    return this.found ? t("trc-found", { contours: String(this.found.contours), nodes: String(this.found.nodes) }) : "";
  }

  private put(id: string, text: string) {
    const e = this.box?.querySelector(`[data-testid="${id}"]`);
    if (e) e.textContent = text;
  }

  private async run() {
    const o = this.image();
    if (!o) return;
    let options;
    try {
      options = this.options();
    } catch (e) {
      this.error = (e as Error).message;
      return this.render();
    }
    this.message = "";
    const r = await this.call<Result & { ids: number[] }>("image.trace", { id: o.id, options, layer: Number(this.layer), keep_image: this.keep });
    if (r) {
      this.message = r.ids.length ? t("trc-done", { contours: String(r.contours), nodes: String(r.nodes) }) : r.warnings.join(" ");
      await this.host.refresh();
    }
    this.render();
  }

  private async addFile() {
    const path = await fileDialog(this.host, { title: t("trc-files"), action: t("trc-files-do"), save: false, command: "image.trace_files", types: [{ label: `${t("file-type-image")} (${IMAGE_EXT.map((x) => `.${x}`).join(", ")})`, ext: IMAGE_EXT }] });
    if (!this.root) return;
    this.host.modal = true;
    if (path && !this.files.some((f) => f.path === path)) this.files.push({ path });
    this.message = "";
    this.render();
  }

  /** Każdy wynik trafia obok swojego obrazu. */
  private async runFiles() {
    let options;
    try {
      options = this.options();
    } catch (e) {
      this.error = (e as Error).message;
      return this.render();
    }
    this.message = "";
    const todo = this.files.filter((f) => !f.done);
    let done = 0;
    for (const folder of new Set(todo.map((f) => folderOf(f.path)))) {
      const part = todo.filter((f) => folderOf(f.path) === folder);
      const r = await this.call<{ done: number; files: { output: string | null; error: string | null }[] }>("image.trace_files", { files: part.map((f) => f.path), folder, format: this.format, options });
      if (!r) break;
      done += r.done;
      r.files.forEach((x, i) => {
        part[i].done = x.output !== null;
        part[i].error = x.error ?? undefined;
      });
    }
    if (!this.error) this.message = t("trc-files-done", { done: String(done), all: String(todo.length) });
    this.render();
  }

  protected view(): (Node | string)[] {
    const o = this.image();
    const layers = this.layerOptions().filter((x) => this.host.scene?.layers.find((l) => String(l.index) === (x as { value: string }).value)?.mode !== "image") as { value: string; label: string }[];
    if (!layers.some((l) => l.value === this.layer)) this.layer = layers.find((l) => l.value === String(this.host.layer))?.value ?? layers[0]?.value ?? "0";
    const flag = (id: "centerline" | "sketch") =>
      this.check(id, "image.trace_preview", this[id], (v) => {
        this[id] = v;
        void this.preview();
      });
    return [
      h("div", { class: "img-body" },
        h("div", { class: "img-side", "data-scroll": "trc-side" },
          h("fieldset", { class: "td-group" }, h("legend", {}, t("trc-group-options")),
            ...NUMBERS.map((k) => this.text(k, "image.trace_preview", this.values[k], (v) => {
              this.values[k] = v;
              this.later();
            }, { decimal: true, unit: UNITS[k] })),
            flag("centerline"), flag("sketch")),
          h("fieldset", { class: "td-group" }, h("legend", {}, t("trc-group-result")),
            this.select("layer", "image.trace", this.layer, layers, (v) => (this.layer = v)),
            this.check("keep", "image.trace", this.keep, (v) => (this.keep = v)),
            h("div", { class: "row" }, this.button("run", "image.trace", () => void this.run(), { cls: "primary", disabled: !o }))),
          h("fieldset", { class: "td-group" }, h("legend", {}, t("trc-group-files")),
            h("p", { class: "muted" }, t("trc-files-help")),
            h("ul", { class: "trc-list", "data-testid": "trc-file-list" }, ...this.files.map((f) => h("li", { title: f.path }, `${f.done ? "✓ " : ""}${nameOf(f.path)}`, f.error ? h("span", { class: "error" }, ` ${f.error}`) : null))),
            this.select("format", "image.trace_files", this.format, [{ value: "svg", label: "SVG" }, { value: "dxf", label: "DXF" }], (v) => {
              this.format = v;
              this.files.forEach((f) => (f.done = false));
            }),
            h("div", { class: "row" },
              this.button("files", "image.trace_files", () => void this.addFile()),
              this.button("files-clear", "image.trace_files", () => {
                this.files = [];
                this.message = "";
                this.render();
              }, { disabled: !this.files.length }),
              this.button("run-files", "image.trace_files", () => void this.runFiles(), { disabled: !this.files.some((f) => !f.done) })))),
        h("div", { class: "img-preview" },
          o ? this.picture : h("p", {}, t("trc-none")),
          h("p", { class: "muted", "data-testid": "trc-info" }, this.info()),
          o ? h("p", { class: "muted" }, t("trc-hint", { name: o.name ?? t("img-title"), id: num(o.id) })) : null)),
      this.errorLine(),
      h("p", { class: "img-message", role: "status", "data-testid": "trc-message" }, this.message),
      h("div", { class: "row" }, h("span", { class: "grow" }), this.button("close", "trace.close", () => this.host.exec("trace.close"))),
    ];
  }
}
