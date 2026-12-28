// Okno „Biblioteka materiałów” (REQ-03-043, REQ-07-083…091): drzewo materiał → grubość →
// operacja, edycja wpisu, zdjęcia, zastosowanie do warstwy, łączenie i eksport plików.

import { confirmDialog } from "./dialogs";
import { h, num } from "./dom";
import { fileDialog, FileType } from "./filedialog";
import { getLang, t } from "./i18n";
import { ToolDialog, ToolDialogHost } from "./tooldialog";

interface Settings {
  mode: string;
  speed: number;
  power_max: number;
  power_min: number;
  passes: number;
  air_assist: boolean;
  params: Record<string, any>;
}

export interface Entry {
  id: string;
  material: string;
  thickness: number | null;
  operation: string;
  device: string | null;
  source: string | null;
  lens_focal: number | null;
  note: string;
  photos: string[];
  settings: Settings;
}

interface MaterialList {
  entries: Entry[];
  tree: { material: string; thicknesses: { thickness: number | null; operations: { operation: string; id: string; device: string | null }[] }[] }[];
  total: number;
  active_device: string | null;
}

interface ImportReport {
  added: number;
  updated: number;
  kept: number;
  unchanged: number;
  conflicts: { id: string; material: string; thickness: number | null; operation: string }[];
  warnings: string[];
}

interface Remote {
  kind: string;
  location: string;
  branch?: string | null;
  auth_env?: string | null;
}

interface SyncCount {
  added: number;
  updated: number;
  deleted: number;
}

interface SyncResult {
  received: SyncCount;
  sent: SyncCount;
  conflicts: ImportReport["conflicts"];
  warnings: string[];
}

export const SOURCES = ["co2", "diode", "fiber", "uv", "ir", "other"];
const MODES = ["line", "fill", "offset_fill", "fill_line", "image", "flood_fill"];

/** Liczba w języku okna. */
export const show = (v: number) => (getLang() === "pl" ? num(v).replace(".", ",") : num(v));

export const entryName = (e: { material: string; thickness: number | null; operation: string }) =>
  `${e.material}${e.thickness === null ? "" : ` ${show(e.thickness)} mm`} – ${e.operation}`;

/** Pola edycji jako tekst; puste = brak wartości. */
interface Draft {
  id: string | null;
  material: string;
  thickness: string;
  operation: string;
  device: string;
  source: string;
  lens: string;
  note: string;
  mode: string;
  speed: string;
  power_max: string;
  power_min: string;
  passes: string;
  interval: string;
  kerf: string;
  air: boolean;
  params: Record<string, any>;
}

export class MaterialsDialog extends ToolDialog {
  private data: MaterialList = { entries: [], tree: [], total: 0, active_device: null };
  private query = "";
  private source = "";
  private mine = false;
  private selected: string | null = null;
  private draft: Draft | null = null;
  private target = 0;
  private merge: { path: string; conflict: string; report: ImportReport } | null = null;
  /** Widok wspólnej biblioteki; pola przeżywają przerysowanie. */
  private shared: { kind: string; location: string; branch: string; auth: string; saved: string; last: number | null; conflict: string; result: SyncResult | null; tried: boolean } | null = null;
  private message = "";
  private photos = new Map<string, string>();
  private profiles: string[] = [];
  private seq = 0;

  constructor(host: ToolDialogHost) {
    super(host, "mat", "materials", "material.close");
  }

  open(p: { layer?: number } = {}) {
    this.target = Number.isInteger(p.layer) ? Number(p.layer) : this.host.layer;
    if (!this.layer()) this.target = this.host.scene?.layers.find((l) => l.role === "cut")?.index ?? 0;
    this.draft = this.merge = this.shared = null;
    this.message = "";
    this.show();
    void this.load();
    return {};
  }

  /** Nowy wpis z ustawieniami warstwy (przycisk w oknie ustawień warstwy). */
  startNew() {
    const l = this.layer() as any;
    if (!l) return;
    this.merge = this.shared = null;
    this.draft = this.toDraft({
      id: "", material: "", thickness: null, operation: "", device: this.host.scene?.device?.name ?? null, source: null, lens_focal: null, note: "", photos: [],
      settings: { mode: l.mode, speed: l.speed, power_max: l.power_max, power_min: l.power_min, passes: l.passes, air_assist: l.air_assist, params: l.params ?? {} },
    });
    this.draft.id = null;
    this.render();
    this.box?.querySelector<HTMLElement>('[data-testid="mat-material"]')?.focus();
  }

  private layer() {
    return this.host.scene?.layers.find((l) => l.index === this.target && l.role === "cut");
  }

  private entry(): Entry | undefined {
    return this.data.entries.find((e) => e.id === this.selected);
  }

  private async load() {
    const mine = ++this.seq;
    try {
      const q: Record<string, unknown> = {};
      if (this.query.trim()) q.query = this.query;
      if (this.source) q.source = this.source;
      if (this.mine && this.host.scene?.device) q.device = this.host.scene.device.name;
      const data = await this.host.rpc.execute<MaterialList>("material.list", q);
      const l = await this.host.rpc.execute<{ profiles: { name: string }[] }>("machine.list", {});
      if (mine !== this.seq || !this.root) return;
      this.data = data;
      this.profiles = l.profiles.map((p) => p.name);
      if (!this.entry()) this.selected = data.entries[0]?.id ?? null;
    } catch (e) {
      if (mine !== this.seq) return;
      this.error = String((e as Error).message ?? e);
    }
    this.render();
    void this.loadPhotos();
  }

  private async loadPhotos() {
    for (const name of this.entry()?.photos ?? []) {
      if (this.photos.has(name)) continue;
      try {
        const p = await this.host.rpc.execute<{ mime: string; data: string }>("material.photo", { name });
        this.photos.set(name, `data:${p.mime};base64,${p.data}`);
      } catch {
        this.photos.set(name, "");
      }
      this.render();
    }
  }

  // ---------- edycja ----------

  private toDraft(e: Entry): Draft {
    const s = e.settings;
    const o = (v: number | null) => (v === null ? "" : show(v));
    return {
      id: e.id, material: e.material, thickness: o(e.thickness), operation: e.operation, device: e.device ?? "", source: e.source ?? "", lens: o(e.lens_focal), note: e.note,
      mode: s.mode, speed: show(s.speed), power_max: show(s.power_max), power_min: show(s.power_min), passes: String(s.passes),
      interval: show(s.params.interval ?? 0.1), kerf: show(s.params.kerf ?? 0), air: s.air_assist, params: s.params,
    };
  }

  private async save() {
    const d = this.draft;
    if (!d) return;
    let entry: unknown;
    try {
      const need = (id: string, v: string) => {
        const n = this.number(id, v);
        if (n === null) throw new Error(t("td-bad-number", { field: t(`mat-${id}`) }));
        return n;
      };
      entry = {
        ...(d.id ? { id: d.id } : {}),
        material: d.material, operation: d.operation, thickness: this.number("thickness", d.thickness), device: d.device.trim() || null, source: d.source || null,
        lens_focal: this.number("lens", d.lens), note: d.note,
        settings: {
          mode: d.mode, speed: need("speed", d.speed), power_max: need("power_max", d.power_max), power_min: need("power_min", d.power_min), passes: need("passes", d.passes),
          air_assist: d.air, params: { ...d.params, interval: need("interval", d.interval), kerf: need("kerf", d.kerf) },
        },
      };
    } catch (e) {
      this.error = String((e as Error).message ?? e);
      return this.render();
    }
    const r = await this.call<{ entry: Entry }>("material.save", { entry });
    if (r) {
      this.draft = null;
      // nowy wpis ma być widoczny także wtedy, gdy nie pasuje do wyszukiwania
      this.query = this.source = "";
      this.mine = false;
      this.selected = r.entry.id;
      this.message = t("mat-saved");
      return this.load();
    }
    this.render();
  }

  private async remove(e: Entry) {
    const yes = await confirmDialog(t("mat-delete-ask", { name: entryName(e) }), t("mat-delete"));
    this.host.modal = true;
    if (!yes) return;
    if (await this.call("material.delete", { ids: [e.id] })) this.message = t("mat-deleted");
    await this.load();
  }

  private async apply(e: Entry) {
    const r = await this.call("material.apply", { layer: this.target, entry_id: e.id });
    if (r) {
      await this.host.refresh();
      this.message = t("mat-applied", { layer: this.layer()?.name ?? String(this.target) });
    }
    this.render();
  }

  // ---------- pliki ----------

  private async pick(o: { title: string; action: string; save: boolean; types: FileType[]; command: string; name?: string }) {
    const path = await fileDialog(this.host, o);
    if (this.root) this.host.modal = true;
    return this.root ? path : null;
  }

  private async addPhoto(e: Entry) {
    const path = await this.pick({ title: t("mat-photo-add"), action: t("mat-choose"), save: false, command: "material.photo_add", types: [{ label: `${t("mat-type-photo")} (.png, .jpg)`, ext: ["png", "jpg", "jpeg"] }] });
    if (!path) return;
    await this.call("material.photo_add", { id: e.id, path });
    const err = this.error;
    await this.load();
    this.error = err;
    this.render();
  }

  private async importFile() {
    const path = await this.pick({ title: t("mat-import"), action: t("mat-choose"), save: false, command: "material.import", types: [{ label: `${t("mat-type-library")} (.json, .csv)`, ext: ["json", "csv"] }] });
    if (!path) return;
    this.draft = this.shared = null;
    await this.preview(path, "keep");
  }

  /** Wynik łączenia przed zapisem. */
  private async preview(path: string, conflict: string) {
    const report = await this.call<ImportReport>("material.import", { path, conflict, dry_run: true });
    this.merge = report ? { path, conflict, report } : null;
    this.render();
  }

  private async doImport() {
    if (!this.merge) return;
    const r = await this.call<ImportReport>("material.import", { path: this.merge.path, conflict: this.merge.conflict });
    if (r) {
      this.merge = null;
      this.message = t("mat-imported", { added: r.added, updated: r.updated });
      return this.load();
    }
    this.render();
  }

  private async exportFile() {
    const path = await this.pick({ title: t("mat-export"), action: t("mat-export-do"), save: true, name: t("mat-file-name"), command: "material.export",
      types: [{ label: `${t("mat-type-json")} (.json)`, ext: ["json"] }, { label: `${t("mat-type-csv")} (.csv)`, ext: ["csv"] }] });
    if (!path) return;
    // polski arkusz: średnik i przecinek dziesiętny
    const r = await this.call<{ entries: number }>("material.export", { path, separator: getLang() === "pl" ? ";" : "," });
    if (r) this.message = t("mat-exported", { n: r.entries });
    this.render();
  }

  // ---------- wspólna biblioteka (REQ-07-093) ----------

  private async openShared() {
    if (this.shared) {
      this.shared = null;
      return this.render();
    }
    const r = await this.call<{ remote: Remote | null; last_sync_ms: number | null }>("material.remote");
    if (r) this.showRemote(r);
    this.render();
  }

  private showRemote(r: { remote: Remote | null; last_sync_ms: number | null }) {
    const m = r.remote;
    this.draft = this.merge = null;
    this.message = "";
    this.shared = { kind: m?.kind ?? "folder", location: m?.location ?? "", branch: m?.branch ?? "", auth: m?.auth_env ?? "", saved: "", last: r.last_sync_ms, conflict: this.shared?.conflict ?? "newer", result: null, tried: false };
    if (m) this.shared.saved = this.remoteKey(this.shared);
  }

  private remoteOf(s: NonNullable<MaterialsDialog["shared"]>): Remote {
    return { kind: s.kind, location: s.location.trim(), ...(s.kind === "git" && s.branch.trim() ? { branch: s.branch.trim() } : {}), ...(s.kind === "http" && s.auth.trim() ? { auth_env: s.auth.trim() } : {}) };
  }

  private remoteKey(s: NonNullable<MaterialsDialog["shared"]>) {
    return JSON.stringify(this.remoteOf(s));
  }

  /** Zapisuje miejsce, gdy się zmieniło. */
  private async saveRemote(remote: Remote | null): Promise<boolean> {
    const r = await this.call<{ remote: Remote | null; last_sync_ms: number | null }>("material.remote_set", { remote });
    if (r) this.showRemote(r);
    return r !== undefined;
  }

  private async sync(dry: boolean) {
    const s = this.shared;
    if (!s) return;
    if (this.remoteKey(s) !== s.saved && !(await this.saveRemote(this.remoteOf(s)))) return this.render();
    const r = await this.call<SyncResult>("material.sync", { conflict: this.shared!.conflict, dry_run: dry });
    if (r && this.shared) {
      this.shared.result = r;
      this.shared.tried = dry;
      if (!dry) {
        this.shared.last = Date.now();
        this.message = t("mat-synced");
        return this.load();
      }
    }
    this.render();
  }

  private sharedView(s: NonNullable<MaterialsDialog["shared"]>): HTMLElement[] {
    const edit = (k: "location" | "branch" | "auth") => (v: string) => {
      s[k] = v;
      s.result = null;
    };
    const r = s.result;
    const line = (key: string, c: SyncCount) => h("li", {}, t(key, { added: c.added, updated: c.updated, deleted: c.deleted }));
    return [
      h("h3", { class: "mat-name" }, t("mat-shared-title")),
      h("p", { class: "muted" }, t("mat-shared-help")),
      this.select("kind", "material.remote_set", s.kind, ["folder", "http", "git"], (v) => {
        s.kind = v;
        s.location = "";
        s.result = null;
        this.render();
      }),
      this.text("location", "material.remote_set", s.location, edit("location"), { placeholder: t(`mat-location-${s.kind}`) }),
      ...(s.kind === "git" ? [this.text("branch", "material.remote_set", s.branch, edit("branch"), { placeholder: t("mat-branch-default") })] : []),
      ...(s.kind === "http" ? [this.text("auth", "material.remote_set", s.auth, edit("auth")), h("p", { class: "muted" }, t("mat-auth-help"))] : []),
      h("div", { class: "row mat-actions" },
        ...(s.kind === "folder" ? [this.button("folder", "material.remote_set", async () => {
          const path = await fileDialog(this.host, { title: t("mat-folder"), action: t("mat-choose"), save: false, folder: true, command: "material.remote_set", types: [{ label: `${t("mat-type-json")} (.json)`, ext: ["json"] }] });
          if (!this.root) return;
          this.host.modal = true;
          if (path) edit("location")(path);
          this.render();
        })] : []),
        this.button("disconnect", "material.remote_set", async () => {
          if (await this.saveRemote(null)) this.message = t("mat-disconnected");
          this.render();
        }, { disabled: !s.saved })),
      this.select("policy", "material.sync", s.conflict, ["newer", "mine", "theirs"], (v) => {
        s.conflict = v;
        s.result = null;
        this.render();
      }),
      h("p", { class: "muted", "data-testid": "mat-last-sync" }, s.last ? t("mat-last-sync", { date: new Date(s.last).toLocaleString(getLang()) }) : t("mat-never-synced")),
      ...(r ? [
        h("ul", { class: "mat-conflicts", "data-testid": "mat-sync-result" }, line(s.tried ? "mat-will-receive" : "mat-received", r.received), line(s.tried ? "mat-will-send" : "mat-sent", r.sent)),
        ...(r.conflicts.length ? [h("p", {}, t("mat-both-changed")), h("ul", { class: "mat-conflicts", "data-testid": "mat-sync-conflicts" }, ...r.conflicts.slice(0, 50).map((c) => h("li", {}, entryName(c))))] : []),
        ...(r.warnings.length ? [h("ul", { class: "td-warnings" }, ...r.warnings.map((w) => h("li", {}, w)))] : []),
      ] : []),
      h("p", { class: "note" }, t("mat-merge-note")),
      h("div", { class: "row mat-actions" },
        h("span", { class: "grow" }),
        this.button("sync-check", "material.sync", () => void this.sync(true)),
        this.button("sync", "material.sync", () => void this.sync(false), { cls: "primary" })),
    ];
  }

  // ---------- widok ----------

  protected view() {
    const search = h("input", { type: "search", "data-testid": "mat-search", "data-command": "material.list", title: t("mat-search.title"), placeholder: t("mat-search"), "aria-label": t("mat-search"), value: this.query });
    search.addEventListener("input", () => {
      this.query = search.value;
      void this.load();
    });
    const dev = this.host.scene?.device?.name;
    return [
      h("p", { class: "muted" }, t("mat-intro")),
      h("div", { class: "row mat-bar" }, search,
        this.select("filter", "material.list", this.source, [{ value: "", label: t("mat-source-any") }, ...SOURCES.map((s) => ({ value: s, label: t(`mat-source-${s}`) }))], (v) => {
          this.source = v;
          void this.load();
        }),
        dev ? this.check("mine", "material.list", this.mine, (v) => {
          this.mine = v;
          void this.load();
        }) : ""),
      h("div", { class: "mat-body" },
        h("div", { class: "mat-tree", "data-scroll": "tree", "data-testid": "mat-tree" }, ...this.tree()),
        h("div", { class: "mat-detail", "data-scroll": "detail" }, ...(this.shared ? this.sharedView(this.shared) : this.merge ? this.mergeView() : this.draft ? this.form(this.draft) : this.detail()))),
      this.errorLine(),
      h("p", { class: "muted mat-message", role: "status", "data-testid": "mat-message" }, this.message),
      h("div", { class: "row" },
        this.button("new", "material.save", () => this.startNew()),
        this.button("import", "material.import", () => void this.importFile()),
        this.button("export", "material.export", () => void this.exportFile(), { disabled: !this.data.total }),
        this.button("shared", "material.remote", () => void this.openShared(), { pressed: this.shared !== null }),
        h("span", { class: "grow" }),
        this.button("test", "test.open", () => {
          this.host.exec("material.close");
          this.host.exec("test.open");
        }),
        this.button("close", "material.close", () => this.host.exec("material.close"))),
    ];
  }

  private tree(): HTMLElement[] {
    if (!this.data.tree.length) return [h("p", { class: "empty", "data-testid": "mat-empty" }, t(this.data.total ? "mat-no-match" : "mat-empty"))];
    return this.data.tree.map((m) => h("section", {}, h("h3", {}, m.material),
      ...m.thicknesses.map((th) => h("div", { class: "mat-thickness" },
        h("span", { class: "mat-mm" }, th.thickness === null ? t("mat-any") : `${show(th.thickness)} mm`),
        h("div", { class: "mat-ops" }, ...th.operations.map((o) => h("button", {
          type: "button", "data-testid": `mat-entry-${o.id}`, "data-command": "material.get", title: [entryName({ ...m, ...th, ...o }), o.device].filter(Boolean).join(", "),
          "aria-pressed": String(o.id === this.selected && !this.draft && !this.merge && !this.shared),
          onclick: () => {
            this.selected = o.id;
            this.draft = this.merge = this.shared = null;
            this.message = "";
            this.render();
            void this.loadPhotos();
          },
        }, h("span", {}, o.operation), o.device ? h("small", {}, o.device) : null)))))));
  }

  private detail(): HTMLElement[] {
    const e = this.entry();
    if (!e) return [];
    const s = e.settings;
    const row = (key: string, v: string) => h("tr", {}, h("th", { scope: "row" }, t(`mat-${key}`)), h("td", {}, v));
    const lines = [
      row("mode", t(`mode-${s.mode}`)), row("speed", `${show(s.speed)} mm/s`), row("power_max", `${show(s.power_max)} %`), row("power_min", `${show(s.power_min)} %`), row("passes", String(s.passes)),
      ...(s.mode === "line" ? [row("kerf", `${show(s.params.kerf ?? 0)} mm`)] : [row("interval", `${show(s.params.interval ?? 0)} mm`)]),
      row("air", t(s.air_assist ? "mat-yes" : "mat-no")),
      ...(e.device ? [row("device", e.device)] : []), ...(e.source ? [row("source", t(`mat-source-${e.source}`))] : []), ...(e.lens_focal ? [row("lens", `${show(e.lens_focal)} mm`)] : []),
    ];
    return [
      h("h3", { class: "mat-name", "data-testid": "mat-name" }, entryName(e)),
      h("table", { "data-testid": "mat-settings" }, h("tbody", {}, ...lines)),
      ...(e.note ? [h("p", { class: "mat-note", "data-testid": "mat-note-text" }, e.note)] : []),
      h("div", { class: "mat-photos" }, ...e.photos.map((n) => h("figure", {},
        h("img", { src: this.photos.get(n) || undefined, alt: t("mat-photo-alt", { name: entryName(e) }), "data-testid": "mat-photo" }),
        h("button", { type: "button", "data-testid": "mat-photo-remove", "data-command": "material.photo_remove", title: t("mat-photo-remove.title"), "aria-label": t("mat-photo-remove"), disabled: this.busy,
          onclick: async () => {
            await this.call("material.photo_remove", { id: e.id, name: n });
            await this.load();
          } }, "×")))),
      h("div", { class: "row mat-actions" },
        this.button("photo-add", "material.photo_add", () => void this.addPhoto(e)),
        this.button("edit", "material.save", () => {
          this.draft = this.toDraft(e);
          this.message = "";
          this.render();
        }),
        this.button("delete", "material.delete", () => void this.remove(e))),
      h("div", { class: "row mat-apply" },
        this.select("layer", "material.apply", String(this.target), this.layerOptions(), (v) => (this.target = Number(v))),
        this.button("apply", "material.apply", () => void this.apply(e), { cls: "primary" })),
    ];
  }

  private form(d: Draft): HTMLElement[] {
    const cmd = "material.save";
    const f = (id: string, k: keyof Draft, o: Parameters<ToolDialog["text"]>[4] = {}) => this.text(id, cmd, d[k] as string, (v) => ((d as any)[k] = v), o);
    const n = (id: string, k: keyof Draft, unit?: string) => f(id, k, { decimal: true, unit });
    const note = h("textarea", { rows: 3, "data-testid": "mat-note", "data-command": cmd, title: t("mat-note.title") });
    note.value = d.note;
    note.addEventListener("input", () => (d.note = note.value));
    return [
      h("h3", { class: "mat-name" }, t(d.id ? "mat-edit" : "mat-new")),
      h("datalist", { id: "mat-devices" }, ...this.profiles.map((p) => h("option", { value: p }))),
      h("datalist", { id: "mat-materials" }, ...this.data.tree.map((m) => h("option", { value: m.material }))),
      h("div", { class: "td-grid" },
        f("material", "material", { list: "mat-materials" }), n("thickness", "thickness", "mm"), f("operation", "operation"),
        this.select("mode", cmd, d.mode, MODES, (v) => (d.mode = v), { optionKey: "mode" }),
        n("speed", "speed", "mm/s"), n("passes", "passes"), n("power_max", "power_max", "%"), n("power_min", "power_min", "%"),
        n("interval", "interval", "mm"), n("kerf", "kerf", "mm"),
        f("device", "device", { list: "mat-devices", placeholder: t("mat-device-any") }),
        this.select("source", cmd, d.source, [{ value: "", label: t("mat-source-none") }, ...SOURCES.map((s) => ({ value: s, label: t(`mat-source-${s}`) }))], (v) => (d.source = v)),
        n("lens", "lens", "mm"), this.check("air", cmd, d.air, (v) => (d.air = v))),
      h("label", { class: "td-field wide" }, h("span", {}, t("mat-note")), note),
      h("div", { class: "row mat-actions" },
        h("span", { class: "grow" }),
        this.button("cancel", cmd, () => {
          this.draft = null;
          this.error = "";
          this.render();
        }),
        this.button("save", cmd, () => void this.save(), { cls: "primary" })),
    ];
  }

  private mergeView(): HTMLElement[] {
    const m = this.merge!;
    const r = m.report;
    return [
      h("h3", { class: "mat-name" }, t("mat-merge")),
      h("p", { class: "mat-path" }, m.path),
      h("p", { "data-testid": "mat-merge-summary" }, t("mat-merge-summary", { added: r.added, conflicts: r.conflicts.length, unchanged: r.unchanged })),
      ...(r.conflicts.length
        ? [this.select("conflict", "material.import", m.conflict, ["keep", "replace", "newer", "both"], (v) => void this.preview(m.path, v)),
          h("ul", { class: "mat-conflicts", "data-testid": "mat-conflicts" }, ...r.conflicts.slice(0, 50).map((c) => h("li", {}, entryName(c))))]
        : []),
      ...(r.warnings.length ? [h("ul", { class: "td-warnings", "data-testid": "mat-warnings" }, ...r.warnings.map((w) => h("li", {}, w)))] : []),
      h("p", { class: "note" }, t("mat-merge-note")),
      h("div", { class: "row mat-actions" },
        h("span", { class: "grow" }),
        this.button("merge-cancel", "material.import", () => {
          this.merge = null;
          this.render();
        }, { key: "cancel" }),
        this.button("merge-do", "material.import", () => void this.doImport(), { cls: "primary", disabled: r.added + r.updated === 0 })),
    ];
  }
}
