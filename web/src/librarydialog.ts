// Okno „Biblioteka grafik” (REQ-03-044, ADR 0021 §4): miniatury plików z folderu programu
// i z folderów użytkownika, kategorie, wyszukiwanie, wstawianie i zapis zaznaczenia.

import { confirmDialog } from "./dialogs";
import { h, num } from "./dom";
import { fileDialog } from "./filedialog";
import { formatSize } from "./files";
import { getLang, t } from "./i18n";
import { IMAGE_EXT } from "./images";
import { ToolDialog, ToolDialogHost } from "./tooldialog";

const ADD_EXT = ["bcraft", "svg", "pdf", "ai", "dxf", "plt", "hpgl", "hpg", ...IMAGE_EXT.filter((x) => !x.startsWith("hei"))];
const local = (v: number) => (getLang() === "pl" ? num(v).replace(".", ",") : num(v));
const last = (path: string) => path.replace(/[\\/]+$/, "").replace(/^.*[\\/]/, "");

interface Item {
  path: string;
  name: string;
  ext: string;
  folder: string;
  category: string;
  bytes: number;
  modified_ms: number;
  own: boolean;
}

interface Listing {
  folders: { path: string; own: boolean; available: boolean }[];
  categories: { folder: string; name: string; count: number }[];
  items: Item[];
  total: number;
  truncated: boolean;
}

/** Miniatura; `png` puste = pliku nie da się wczytać. */
interface Thumb {
  png: string;
  size: [number, number] | null;
  error: string;
}

export class LibraryDialog extends ToolDialog {
  private data: Listing = { folders: [], categories: [], items: [], total: 0, truncated: false };
  private query = "";
  /** Wybrany folder i kategoria; `null` = wszystkie. */
  private where: { folder: string; category: string | null } | null = null;
  private selected: string | null = null;
  private width = "";
  private edit = { name: "", category: "" };
  private fresh = { name: "", category: "" };
  private message = "";
  private seq = 0;
  private thumbs = new Map<string, Thumb>();
  private wanted: Item[] = [];
  private drawing = false;
  /** Miniatury powstają dopiero dla widocznych kafelków. */
  private seen: IntersectionObserver | null = null;

  constructor(host: ToolDialogHost) {
    super(host, "lib", "library", "library.close");
  }

  open() {
    this.message = "";
    this.seen = new IntersectionObserver((list) => {
      for (const e of list) {
        const i = e.isIntersecting && this.data.items.find((x) => x.path === (e.target as HTMLElement).dataset.path);
        if (i && !this.thumbs.has(this.key(i)) && !this.wanted.includes(i)) this.wanted.push(i);
      }
      void this.draw();
    });
    this.show();
    void this.load();
    return {};
  }

  close() {
    this.seen?.disconnect();
    this.seen = null;
    this.wanted = [];
    this.seq++;
    return super.close();
  }

  /** Od zaznaczenia zależy tylko przycisk zapisu. */
  refresh() {
    const b = this.box?.querySelector<HTMLButtonElement>('[data-testid="lib-save"]');
    if (b) b.disabled = !this.host.scene?.selection.length;
  }

  private key(i: Item) {
    return `${i.path}|${i.modified_ms}`;
  }

  private item() {
    return this.data.items.find((i) => i.path === this.selected);
  }

  private async load() {
    const n = ++this.seq;
    try {
      const p: Record<string, unknown> = {};
      if (this.query.trim()) p.query = this.query;
      if (this.where) {
        p.folder = this.where.folder;
        if (this.where.category !== null) p.category = this.where.category;
      }
      const data = await this.host.rpc.execute<Listing>("library.list", p);
      if (n !== this.seq || !this.root) return;
      this.data = data;
      if (!this.item()) this.pick(null);
    } catch (e) {
      if (n !== this.seq) return;
      this.error = String((e as Error).message ?? e);
    }
    this.render();
  }

  protected render() {
    super.render();
    this.seen?.disconnect();
    for (const e of this.box?.querySelectorAll<HTMLElement>(".lib-tile") ?? []) this.seen?.observe(e);
  }

  /** Kolejka miniatur: po jednej, żeby inne polecenia nie czekały. */
  private async draw() {
    if (this.drawing) return;
    this.drawing = true;
    try {
      for (let i = this.wanted.shift(); i && this.root; i = this.wanted.shift()) {
        let th: Thumb;
        try {
          th = { ...(await this.host.rpc.execute<Omit<Thumb, "error">>("library.thumb", { path: i.path, max_size: 240 })), error: "" };
        } catch (e) {
          th = { png: "", size: null, error: String((e as Error).message ?? e) };
        }
        this.thumbs.set(this.key(i), th);
        const tile = [...(this.box?.querySelectorAll<HTMLElement>(".lib-tile") ?? [])].find((e) => e.dataset.path === i.path);
        tile?.querySelector(".lib-picture")?.replaceChildren(this.picture(i));
        if (i.path === this.selected) this.box?.querySelector('[data-testid="lib-size"]')?.replaceChildren(this.sizeText(i));
      }
    } finally {
      this.drawing = false;
    }
  }

  private picture(i: Item): Node {
    const th = this.thumbs.get(this.key(i));
    if (!th) return document.createTextNode("");
    return th.png ? h("img", { src: `data:image/png;base64,${th.png}`, alt: "" }) : h("span", { class: "muted", title: th.error }, t("lib-no-picture"));
  }

  private sizeText(i: Item): string {
    const th = this.thumbs.get(this.key(i));
    if (th?.error) return th.error;
    return `${i.ext.toUpperCase()}, ${formatSize(i.bytes)}${th?.size ? `, ${local(Math.round(th.size[0] * 10) / 10)} × ${local(Math.round(th.size[1] * 10) / 10)} mm` : ""}`;
  }

  private pick(i: Item | null) {
    this.selected = i?.path ?? null;
    this.edit = { name: i?.name ?? "", category: i?.category ?? "" };
  }

  // ---------- polecenia ----------

  private async files<T>(o: Parameters<typeof fileDialog>[1], f: (path: string) => Promise<T>) {
    const path = await fileDialog(this.host, o);
    if (!this.root) return;
    this.host.modal = true;
    if (path) await f(path);
  }

  private async insert() {
    const i = this.item();
    if (!i) return;
    let width: number | null;
    try {
      width = this.number("width", this.width);
    } catch (e) {
      this.error = (e as Error).message;
      return this.render();
    }
    // środek obszaru roboczego: grafika z pliku mogła leżeć gdziekolwiek
    const [w, ht] = this.host.scene!.workspace;
    const r = await this.call("library.insert", { path: i.path, x: w / 2, y: ht / 2, ...(width === null ? {} : { width }) });
    if (r) {
      await this.host.refresh();
      this.host.exec("library.close");
      return;
    }
    this.render();
  }

  private async save(replace = false): Promise<void> {
    const r = await this.call<{ path: string }>("library.save", { ...this.fresh, replace });
    if (r) {
      this.message = t("lib-saved", { name: this.fresh.name });
      this.fresh.name = "";
      this.query = "";
      this.where = null;
      this.selected = r.path;
      await this.load();
      const i = this.item();
      if (i) this.pick(i);
    } else if (!replace && this.errorCode === "exists") {
      this.error = "";
      const yes = await confirmDialog(t("lib-replace-ask", { name: this.fresh.name }), t("lib-replace"));
      this.host.modal = true;
      if (yes) return this.save(true);
    }
    this.render();
  }

  private async change() {
    const i = this.item();
    if (!i) return;
    const r = await this.call<{ path: string }>("library.move", { path: i.path, ...this.edit });
    if (r) {
      this.selected = r.path;
      this.message = t("lib-changed");
      return this.load();
    }
    this.render();
  }

  private async remove() {
    const i = this.item();
    if (!i) return;
    const yes = await confirmDialog(t("lib-remove-ask", { name: i.name }), t("lib-remove"));
    this.host.modal = true;
    if (!yes) return;
    if (await this.call("library.remove", { path: i.path })) {
      this.message = t("lib-removed", { name: i.name });
      return this.load();
    }
    this.render();
  }

  private addFile() {
    return this.files({ title: t("lib-add"), action: t("lib-add-do"), save: false, command: "library.add", types: [{ label: t("file-type-any"), ext: ADD_EXT }] }, async (path) => {
      const r = await this.call<{ paths: string[] }>("library.add", { paths: [path], category: this.where?.category ?? "" });
      if (!r) return this.render();
      this.message = t("lib-added", { name: last(r.paths[0]) });
      this.selected = r.paths[0];
      await this.load();
      const i = this.item();
      if (i) this.pick(i);
      this.render();
    });
  }

  private addFolder() {
    return this.files({ title: t("lib-folder-add"), action: t("lib-folder-do"), save: false, folder: true, command: "library.folders", types: [{ label: t("file-type-any"), ext: ADD_EXT }] }, async (path) => {
      if (await this.call("library.folders", { add: path })) return this.load();
      this.render();
    });
  }

  private async dropFolder(path: string) {
    if (await this.call("library.folders", { remove: path })) {
      if (this.where?.folder === path) this.where = null;
      return this.load();
    }
    this.render();
  }

  // ---------- widok ----------

  private place(id: string, label: string, count: number | null, where: LibraryDialog["where"], cls = "") {
    const on = this.where?.folder === where?.folder && this.where?.category === where?.category;
    return h("button", {
      type: "button", class: cls, "data-testid": id, "data-command": "library.list", title: label, "aria-pressed": String(on),
      onclick: () => {
        this.where = where;
        this.message = "";
        void this.load();
      },
    }, h("span", {}, label), count === null ? null : h("small", {}, String(count)));
  }

  private places(): HTMLElement[] {
    const c = this.data.categories;
    return [
      this.place("lib-all", t("lib-all"), this.data.total, null),
      ...this.data.folders.flatMap((f, n) => {
        const mine = c.filter((x) => x.folder === f.path);
        const name = f.own ? t("lib-own") : last(f.path) || f.path;
        return [
          h("div", { class: "lib-folder" },
            this.place(`lib-folder-${n}`, f.available ? name : t("lib-offline", { name }), mine.reduce((s, x) => s + x.count, 0), { folder: f.path, category: null }),
            f.own ? null : h("button", { type: "button", class: "lib-drop", "data-testid": `lib-drop-${n}`, "data-command": "library.folders", title: t("lib-folder-drop.title"), "aria-label": t("lib-folder-drop"), disabled: this.busy, onclick: () => void this.dropFolder(f.path) }, "×")),
          ...mine.filter((x) => x.name).map((x) => this.place(`lib-category-${n}-${x.name}`, x.name.replace(/\//g, " / "), x.count, { folder: f.path, category: x.name }, "lib-sub")),
        ];
      }),
    ];
  }

  private tile(i: Item) {
    return h("button", {
      type: "button", class: "lib-tile", "data-path": i.path, "data-testid": "lib-tile", "data-command": "library.thumb", title: i.category ? `${i.name} (${i.category})` : i.name, "aria-pressed": String(i.path === this.selected),
      onclick: () => {
        this.pick(i);
        this.message = "";
        this.render();
      },
      ondblclick: () => void this.insert(),
    }, h("span", { class: "lib-picture" }, this.picture(i)), h("span", { class: "lib-name" }, i.name));
  }

  private detail(): (Node | string)[] {
    const i = this.item();
    if (!i) return [h("p", { class: "muted" }, t("lib-choose"))];
    return [
      h("h3", { class: "mat-name", "data-testid": "lib-name-shown" }, i.name),
      h("p", { class: "muted", "data-testid": "lib-size" }, this.sizeText(i)),
      this.text("width", "library.insert", this.width, (v) => (this.width = v), { decimal: true, unit: "mm", placeholder: t("lib-width-file") }),
      h("div", { class: "row" }, this.button("insert", "library.insert", () => void this.insert(), { cls: "primary" })),
      ...(i.own
        ? [h("fieldset", { class: "td-group" }, h("legend", {}, t("lib-group-edit")),
          this.text("name", "library.move", this.edit.name, (v) => (this.edit.name = v)),
          this.text("category", "library.move", this.edit.category, (v) => (this.edit.category = v), { list: "lib-categories" }),
          h("div", { class: "row" }, this.button("change", "library.move", () => void this.change()), this.button("remove", "library.remove", () => void this.remove())))]
        : [h("p", { class: "muted mat-path" }, i.path)]),
    ];
  }

  protected view(): (Node | string)[] {
    const search = h("input", { type: "search", "data-testid": "lib-search", "data-command": "library.list", title: t("lib-search.title"), placeholder: t("lib-search"), "aria-label": t("lib-search"), value: this.query });
    search.addEventListener("input", () => {
      this.query = search.value;
      void this.load();
    });
    const own = this.data.categories.filter((c) => c.name && this.data.folders.some((f) => f.own && f.path === c.folder));
    return [
      h("div", { class: "row mat-bar" }, search, this.button("add", "library.add", () => void this.addFile()), this.button("folder-add", "library.folders", () => void this.addFolder())),
      h("datalist", { id: "lib-categories" }, ...own.map((c) => h("option", { value: c.name }))),
      h("div", { class: "lib-body" },
        h("div", { class: "lib-places", "data-scroll": "places" }, ...this.places()),
        h("div", { class: "lib-grid", "data-scroll": "grid", "data-testid": "lib-grid" },
          ...(this.data.items.length ? this.data.items.map((i) => this.tile(i)) : [h("p", { class: "empty", "data-testid": "lib-empty" }, t(this.data.total ? "lib-no-match" : "lib-empty"))])),
        h("div", { class: "lib-detail", "data-scroll": "detail" }, ...this.detail(),
          h("fieldset", { class: "td-group" }, h("legend", {}, t("lib-group-save")),
            this.text("new-name", "library.save", this.fresh.name, (v) => (this.fresh.name = v)),
            this.text("new-category", "library.save", this.fresh.category, (v) => (this.fresh.category = v), { list: "lib-categories" }),
            h("div", { class: "row" }, this.button("save", "library.save", () => void this.save(), { disabled: !this.host.scene?.selection.length }))))),
      this.data.truncated ? h("p", { class: "muted" }, t("lib-truncated")) : "",
      this.errorLine(),
      h("p", { class: "muted mat-message", role: "status", "data-testid": "lib-message" }, this.message),
      h("div", { class: "row" }, h("span", { class: "grow" }), this.button("close", "library.close", () => this.host.exec("library.close"))),
    ];
  }
}
