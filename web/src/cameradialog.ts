// Okno „Kamera” (REQ-03-045, ADR 0022 §7): lista kamer i mozaika, podgląd na żywo, źródło,
// regulacje i presety, kalibracja obiektywu, wyrównanie do stołu i nakładka.

import { confirmDialog } from "./dialogs";
import { h, num } from "./dom";
import { fileDialog } from "./filedialog";
import { getLang, t } from "./i18n";
import { Option, ToolDialog, ToolDialogHost } from "./tooldialog";

type Point = [number, number];
type Kind = "usb" | "mjpeg" | "http" | "rtsp" | "file";
type Tab = "source" | "picture" | "lens" | "align" | "overlay";
const TABS: Tab[] = ["source", "picture", "lens", "align", "overlay"];

interface Source {
  kind: Kind;
  device?: string;
  size?: Point | null;
  url?: string;
  auth_env?: string | null;
  path?: string;
}

interface Quality {
  grade: "good" | "fair" | "poor";
  rms: number;
  max: number;
  coverage: number;
  tilt: number;
  views: number;
  points: number;
}

interface Camera {
  name: string;
  source: Source;
  device: string | null;
  in_overlay: boolean;
  on_head: boolean;
  presets: Record<string, unknown>;
  lens: { model: string; quality: Quality | null } | null;
  alignment: { method: string; points: number; rms: number | null; max: number | null } | null;
  active: boolean;
  open: boolean;
  views: number;
}

interface Overlay {
  present: boolean;
  visible: boolean;
  opacity: number;
  blur: number;
  cameras: string[];
}

interface Listing {
  cameras: Camera[];
  overlay: Overlay;
  targets: { marks: Point[]; markers: unknown[] } | null;
}

interface Control {
  name: string;
  value: number;
  min: number;
  max: number;
  step: number;
  auto: boolean | null;
}

/** Podgląd jednej kamery; element przeżywa przerysowania okna. */
interface Live {
  box: HTMLElement;
  img: HTMLImageElement;
  note: HTMLElement;
  seq?: number;
  running: boolean;
}

const local = (v: number, d = 2) => {
  const s = num(Math.round(v * 10 ** d) / 10 ** d);
  return getLang() === "pl" ? s.replace(".", ",") : s;
};
const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));

export class CameraDialog extends ToolDialog {
  private data: Listing = { cameras: [], overlay: { present: false, visible: true, opacity: 1, blur: 0, cameras: [] }, targets: null };
  /** Wybrana kamera; `null` = nowa. */
  private name: string | null = null;
  private tab: Tab = "source";
  private mosaic = false;
  private flat = false;
  private message = "";
  private lives = new Map<string, Live>();
  private opened = 0;
  private edit = { name: "", kind: "usb" as Kind, device: "", url: "", auth: "", path: "", only: false, overlay: true, head: false, size: "" };
  private devices: { id: string; name: string }[] = [];
  private controls: Control[] | null = null;
  /** Rośnie przy każdej zmianie regulacji: spóźniony odczyt nie nadpisuje nowszej wartości. */
  private changes = 0;
  private sizes: Point[] = [];
  private preset = "";
  private pattern = { kind: "chessboard", cols: "", rows: "", step: "" };
  private model = "auto";
  /** Punkty rozpoznane na ostatnim zdjęciu wzorca. */
  private found: { points: Point[]; size: Point } | null = null;
  /** Zdjęcie do wskazywania krzyżyków i wskazane punkty (indeks jak w `targets.marks`). */
  private photo: { png: string; size: Point } | null = null;
  private clicks: (Point | null)[] = [];
  private current = 0;
  private zoom = 1;
  private height = "";
  private scanning = false;

  constructor(host: ToolDialogHost) {
    super(host, "cam", "camera", "camera.close");
  }

  open() {
    this.message = "";
    this.opened++;
    this.show();
    void this.load(true);
    return {};
  }

  close() {
    this.opened++;
    this.lives.clear();
    this.photo = this.found = null;
    return super.close();
  }

  refresh() {
    // nakładkę mógł zmienić agent albo przycisk na pasku
    if (this.root && !this.busy) void this.load();
  }

  private cam(): Camera | undefined {
    return this.data.cameras.find((c) => c.name === this.name);
  }

  private async load(first = false) {
    const n = this.opened;
    try {
      const data = await this.host.rpc.execute<Listing>("camera.list", {});
      if (n !== this.opened || !this.root) return;
      const same = JSON.stringify(data) === JSON.stringify(this.data);
      this.data = data;
      if (first || (this.name !== null && !this.cam())) this.choose(data.cameras.find((c) => c.active) ?? data.cameras[0] ?? null, first);
      else if (same) return;
    } catch (e) {
      this.error = String((e as Error).message ?? e);
    }
    this.render();
    if (first && !this.data.cameras.length) void this.findDevices();
  }

  private choose(c: Camera | null, first = false) {
    this.name = c?.name ?? null;
    if (!c || first) this.tab = c ? "picture" : "source";
    this.changes++;
    this.controls = null;
    this.sizes = [];
    this.found = this.photo = null;
    this.clicks = [];
    const s = c?.source;
    this.edit = {
      name: c?.name ?? "", kind: s?.kind ?? "usb", device: s?.device ?? "", url: s?.url ?? "", auth: s?.auth_env ?? "", path: s?.path ?? "",
      only: !!c?.device, overlay: c?.in_overlay ?? true, head: c?.on_head ?? false, size: s?.size ? s.size.join("x") : "",
    };
    if (c && this.tab === "picture") void this.loadControls();
    if (s?.kind === "usb") void this.findDevices();
  }

  // ---------- podgląd na żywo ----------

  private live(c: Camera, large: boolean): HTMLElement {
    let l = this.lives.get(c.name);
    if (!l) {
      const img = h("img", { alt: t("cam-live", { name: c.name }), "data-testid": `cam-live-${c.name}` });
      const note = h("span", { class: "cam-note" }, t("cam-waiting"));
      l = { img, note, box: h("div", { class: "cam-live" }, img, note), running: false };
      this.lives.set(c.name, l);
    }
    l.box.classList.toggle("large", large);
    l.box.querySelectorAll(".cam-dot").forEach((d) => d.remove());
    if (large && this.found && this.tab === "lens") this.dots(l.box, this.found.points, this.found.size);
    if (!l.running) void this.stream(c, l);
    return l.box;
  }

  private dots(box: HTMLElement, points: Point[], size: Point) {
    for (const [x, y] of points) box.append(h("i", { class: "cam-dot", style: `left:${((x + 0.5) / size[0]) * 100}%;top:${((y + 0.5) / size[1]) * 100}%` }));
  }

  private async stream(c: Camera, l: Live) {
    const n = this.opened;
    l.running = true;
    // pojedyncze zdjęcia nie muszą iść jedno za drugim
    const gap = c.source.kind === "file" || c.source.kind === "http" ? 500 : 60;
    await wait(0);
    while (n === this.opened && l.box.isConnected && this.lives.get(c.name) === l) {
      try {
        const large = l.box.classList.contains("large");
        const r = await this.host.rpc.call<{ seq: number; jpeg: string }>("gui.camera_frame", {
          camera: c.name, after: l.seq, max_size: large ? 1280 : 480, rectified: large && this.flat && !!c.lens });
        l.seq = r.seq;
        l.img.src = `data:image/jpeg;base64,${r.jpeg}`;
        l.box.dataset.live = "true";
        l.note.textContent = "";
        await wait(gap);
      } catch (e) {
        l.box.dataset.live = "false";
        l.note.textContent = String((e as Error).message ?? e);
        await wait(2000);
      }
    }
    l.running = false;
  }

  // ---------- polecenia ----------

  /** Polecenie, po którym okno czyta stan od nowa. */
  private async act<T>(id: string, params: unknown, done?: (r: T) => string | void): Promise<T | undefined> {
    this.message = "";
    const r = await this.call<T>(id, params);
    if (r !== undefined) {
      this.message = done?.(r) || "";
      const keep = this.error;
      await this.load();
      this.error = keep;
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

  /** Odczyt w tle: nie blokuje przycisków. */
  private read<T>(id: string, params: unknown): Promise<T> {
    this.host.commandLog.push(id);
    return this.host.rpc.execute<T>(id, params);
  }

  private async findDevices() {
    const n = this.opened;
    try {
      this.devices = (await this.read<{ devices: { id: string; name: string }[] }>("camera.devices", {})).devices;
      if (!this.edit.device && this.devices.length) this.edit.device = this.devices[0].id;
    } catch (e) {
      this.error = String((e as Error).message ?? e);
    }
    if (n === this.opened) this.render();
  }

  private source(): Source {
    const e = this.edit;
    const auth = e.auth.trim() || null;
    switch (e.kind) {
      case "usb":
        return { kind: "usb", device: e.device, ...(e.size ? { size: e.size.split("x").map(Number) as Point } : {}) };
      case "file":
        return { kind: "file", path: e.path.trim() };
      default:
        return { kind: e.kind, url: e.url.trim(), ...(auth ? { auth_env: auth } : {}) };
    }
  }

  private async save() {
    const e = this.edit;
    const old = this.name;
    const r = await this.call<{ name: string }>("camera.save", {
      name: e.name.trim(), ...(old === null ? {} : { old }), source: this.source(),
      device: e.only ? (this.host.scene?.device?.name ?? this.cam()?.device ?? null) : null, in_overlay: e.overlay, on_head: e.head });
    if (r) {
      this.lives.delete(old ?? "");
      this.lives.delete(r.name);
      this.name = r.name;
      this.message = t("cam-saved", { name: r.name });
      await this.load();
      this.choose(this.cam() ?? null);
    }
    this.render();
  }

  private async remove() {
    const c = this.cam();
    if (!c) return;
    const yes = await confirmDialog(t("cam-remove-ask", { name: c.name }), t("cam-remove"));
    this.host.modal = true;
    if (yes) await this.act("camera.remove", { name: c.name }, () => t("cam-removed", { name: c.name }));
  }

  private async pickFile() {
    const path = await fileDialog(this.host, { title: t("cam-path"), action: t("cam-path-do"), save: false, command: "camera.save", types: [{ label: t("file-type-any"), ext: ["jpg", "jpeg", "png", "bmp", "tif", "tiff", "webp"] }] });
    if (!this.root) return;
    this.host.modal = true;
    if (path) this.edit.path = path;
    this.render();
  }

  private async savePng(command: string, params: object, name: string) {
    const path = await fileDialog(this.host, { title: t("cam-png"), action: t("cam-png-do"), save: true, name, command, types: [{ label: "PNG", ext: ["png"] }] });
    if (!this.root) return;
    this.host.modal = true;
    if (path) await this.act<{ width: number; height: number }>(command, { ...params, path }, (r) => t("cam-png-saved", { size: `${r.width} × ${r.height}` }));
  }

  private takeControls(r: { controls: Control[]; sizes?: Point[] }) {
    this.changes++;
    this.controls = r.controls;
    this.sizes = r.sizes ?? [];
  }

  private async loadControls() {
    const name = this.name;
    const n = this.opened;
    const changes = this.changes;
    if (name === null) return;
    let r: { controls: Control[]; sizes: Point[] } | null = null;
    try {
      r = await this.read("camera.controls", { camera: name });
    } catch {
      // powód widać na podglądzie; drugi raz nie jest potrzebny
    }
    if (this.name !== name || n !== this.opened || changes !== this.changes) return;
    this.takeControls(r ?? { controls: [] });
    this.render();
  }

  private async setControl(c: Control, value: number, auto: boolean) {
    const r = await this.call<{ controls: Control[]; sizes: Point[] }>("camera.control_set", { camera: this.name, name: c.name, value, auto }, false);
    if (r) this.takeControls(r);
    this.render();
  }

  private async presetDo(command: string, preset: string) {
    await this.act<{ controls?: Control[]; sizes?: Point[] }>(command, { camera: this.name, preset }, (r) => {
      if (r.controls) this.takeControls({ controls: r.controls, sizes: r.sizes });
      if (command === "camera.preset_save") this.preset = "";
    });
  }

  private patternParams() {
    const int = (id: "cols" | "rows") => {
      const v = this.number(id, this.pattern[id]);
      return v === null ? {} : { [id]: v };
    };
    const step = this.number("step", this.pattern.step);
    return { kind: this.pattern.kind, ...int("cols"), ...int("rows"), ...(step === null ? {} : { step }) };
  }

  /** Rysuje w projekcie i zamyka okno, żeby było widać wynik. */
  private async drawPattern(command: string, params: unknown) {
    const r = await this.call(command, params);
    if (r === undefined) return this.render();
    await this.host.refresh();
    this.host.exec("camera.close");
  }

  private addView() {
    this.found = null;
    void this.act<{ views: number; points: Point[]; size: Point }>("camera.calibrate_add", { camera: this.name, ...this.patternParams() }, (r) => {
      this.found = { points: r.points, size: r.size };
      return t("cam-view-added", { points: r.points.length, views: r.views });
    });
  }

  private solve() {
    void this.act<{ alignment_removed: boolean }>("camera.calibrate_solve", { camera: this.name, ...(this.model === "auto" ? {} : { model: this.model }) }, (r) => {
      this.found = null;
      return t(r.alignment_removed ? "cam-solved-again" : "cam-solved");
    });
  }

  private aligned = (r: { alignment: { rms: number | null; max: number | null }; warnings: string[]; markers: number[] }) => {
    this.photo = null;
    this.clicks = [];
    const a = r.alignment;
    return [a.max === null ? t("cam-aligned-blind") : t("cam-aligned", { rms: local(a.rms ?? 0), max: local(a.max) }), ...r.warnings.filter((w) => w !== "few_points").map((w) => t(`cam-warn-${w}`))].join(" ");
  };

  private async takePhoto() {
    const r = await this.call<{ png: string; width: number; height: number }>("camera.capture", { camera: this.name, rectified: false, max_size: 4096 });
    if (r) {
      this.photo = { png: r.png, size: [r.width, r.height] };
      this.clicks = this.data.targets?.marks.map(() => null) ?? [];
      this.current = 0;
      this.zoom = 1;
      this.message = "";
    }
    this.render();
  }

  private point(e: MouseEvent) {
    const img = e.currentTarget as HTMLImageElement;
    const b = img.getBoundingClientRect();
    const [w, ht] = this.photo!.size;
    this.clicks[this.current] = [((e.clientX - b.left) / b.width) * w - 0.5, ((e.clientY - b.top) / b.height) * ht - 0.5];
    const next = this.clicks.findIndex((c, i) => i > this.current && !c);
    if (next >= 0) this.current = next;
    this.render();
  }

  private alignPoints() {
    const marks = this.data.targets!.marks;
    const points = this.clicks.flatMap((px, i) => (px ? [{ px, mm: marks[i] }] : []));
    void this.act("camera.align", { camera: this.name, size: this.photo!.size, points }, this.aligned);
  }

  private look(p: Partial<Overlay>) {
    Object.assign(this.data.overlay, p);
    void this.act("camera.overlay_set", p);
  }

  /** Skanowanie stołu kamerą na głowicy: przejazd, postój, zdjęcie. */
  private async scan(camera: string) {
    const height = this.number("height", this.height);
    const n = this.opened;
    const go = () => this.scanning && n === this.opened;
    this.scanning = true;
    this.message = this.error = "";
    this.render();
    try {
      const plan = await this.read<{ positions: Point[]; whole: boolean }>("camera.scan_start", { camera, ...(height === null ? {} : { height }) });
      for (const [i, [x, y]] of plan.positions.entries()) {
        if (!go()) break;
        this.message = t("cam-scan-step", { n: i + 1, all: plan.positions.length });
        this.render();
        await this.read("device.set_position", { x, y });
        await this.arrive([x, y], go);
        // obraz bez drgań po zatrzymaniu
        await wait(300);
        if (go()) await this.read("camera.scan_shot", {});
      }
      if (go()) {
        await this.read("camera.scan_finish", {});
        this.message = t(plan.whole ? "cam-scan-done" : "cam-scan-partial");
        await this.host.refresh();
      } else this.message = t("cam-scan-stopped");
    } catch (e) {
      this.message = "";
      this.error = String((e as Error).message ?? e);
    }
    this.scanning = false;
    const keep = this.error;
    if (n === this.opened) await this.load();
    this.error = keep;
    this.render();
  }

  private async arrive(to: Point, go: () => boolean) {
    const end = Date.now() + 120_000;
    while (go()) {
      const s = await this.host.rpc.execute<{ state: { state: string }; head: Point | null }>("machine.status", {});
      if (s.state.state === "alarm") throw new Error(t("cam-scan-alarm"));
      if (s.state.state === "idle" && s.head && Math.hypot(s.head[0] - to[0], s.head[1] - to[1]) < 0.1) return;
      if (Date.now() > end) throw new Error(t("cam-scan-timeout"));
      await wait(100);
    }
  }

  private async stopScan() {
    this.scanning = false;
    await this.read("device.jog_cancel", {}).catch(() => undefined);
  }

  // ---------- widok ----------

  private stage(): HTMLElement {
    const c = this.cam();
    if (this.mosaic)
      return h("div", { class: "cam-mosaic", "data-testid": "cam-mosaic" }, ...this.data.cameras.map((x) =>
        h("figure", {}, this.live(x, false), h("figcaption", {}, x.name))));
    if (!c) return h("div", { class: "cam-stage" }, h("p", { class: "empty" }, t("cam-none")));
    if (this.tab === "align" && this.photo) {
      const img = h("img", { src: `data:image/png;base64,${this.photo.png}`, alt: t("cam-photo-alt"), "data-testid": "cam-photo", onclick: (e: MouseEvent) => this.point(e) });
      const box = h("div", { class: "cam-photo", style: `width:${this.zoom * 100}%` }, img);
      this.clicks.forEach((p, i) => {
        if (p) box.append(h("i", { class: "cam-mark", style: `left:${((p[0] + 0.5) / this.photo!.size[0]) * 100}%;top:${((p[1] + 0.5) / this.photo!.size[1]) * 100}%` }, String(i + 1)));
      });
      return h("div", { class: "cam-stage zoomed", "data-scroll": "photo" }, box);
    }
    return h("div", { class: "cam-stage" }, this.live(c, true));
  }

  private badge(c: Camera) {
    return c.alignment ? t("cam-state-aligned") : c.lens ? t("cam-state-lens") : t("cam-state-raw");
  }

  private list(): HTMLElement {
    return h("div", { class: "cam-list", "data-scroll": "list" },
      ...this.data.cameras.map((c) =>
        h("button", {
          type: "button", "data-testid": `cam-pick-${c.name}`, "data-command": "camera.list", title: c.active ? c.name : t("cam-other", { name: c.name, device: c.device ?? "" }), "aria-pressed": String(c.name === this.name),
          onclick: () => {
            this.mosaic = false;
            this.message = this.error = "";
            this.choose(c);
            this.render();
          },
        }, h("span", {}, c.name), h("small", {}, this.badge(c)))),
      this.button("new", "camera.save", () => {
        this.mosaic = false;
        this.message = this.error = "";
        this.choose(null);
        void this.findDevices();
      }),
      this.button("mosaic", "camera.list", () => {
        this.mosaic = !this.mosaic;
        this.render();
      }, { pressed: this.mosaic, disabled: this.data.cameras.length < 2 }));
  }

  private sourceTab(): (Node | null)[] {
    const e = this.edit;
    const kinds: Kind[] = ["usb", "mjpeg", "http", "rtsp", "file"];
    const dev = this.host.scene?.device?.name ?? this.cam()?.device;
    const known: Option[] = this.devices.map((d) => ({ value: d.id, label: d.name }));
    if (e.device && !this.devices.some((d) => d.id === e.device || d.name === e.device)) known.unshift({ value: e.device, label: t("cam-device-gone", { name: e.device }) });
    if (!known.length) known.push({ value: "", label: t("cam-device-none") });
    const sizes: Option[] = [{ value: "", label: t("cam-size-max") }, ...this.sizes.map((s) => ({ value: s.join("x"), label: `${s[0]} × ${s[1]}` }))];
    if (e.size && !this.sizes.some((s) => s.join("x") === e.size)) sizes.push({ value: e.size, label: e.size.replace("x", " × ") });
    return [
      this.text("name", "camera.save", e.name, (v) => (e.name = v)),
      this.select("kind", "camera.save", e.kind, kinds, (v) => {
        e.kind = v as Kind;
        if (v === "usb") void this.findDevices();
        this.render();
      }),
      ...(e.kind === "usb"
        ? [this.select("device", "camera.save", e.device, known, (v) => (e.device = v)),
          this.select("size", "camera.save", e.size, sizes, (v) => (e.size = v)),
          h("div", { class: "row" }, this.button("find", "camera.devices", () => void this.findDevices()))]
        : e.kind === "file"
          ? [this.text("path", "camera.save", e.path, (v) => (e.path = v)), h("div", { class: "row" }, this.button("browse", "camera.save", () => void this.pickFile()))]
          : [this.text("url", "camera.save", e.url, (v) => (e.url = v), { placeholder: e.kind === "rtsp" ? "rtsp://" : "http://" }),
            this.text("auth", "camera.save", e.auth, (v) => (e.auth = v)),
            e.kind === "rtsp" ? h("p", { class: "muted" }, t("cam-rtsp-hint")) : null]),
      dev ? this.check("only", "camera.save", e.only, (v) => (e.only = v)) : null,
      this.check("in-overlay", "camera.save", e.overlay, (v) => (e.overlay = v)),
      this.check("on-head", "camera.save", e.head, (v) => (e.head = v)),
      h("div", { class: "row" }, this.cam() ? this.button("remove", "camera.remove", () => void this.remove()) : null, this.button("save", "camera.save", () => void this.save(), { cls: "primary", key: this.cam() ? "save" : "add" })),
    ];
  }

  private control(c: Control) {
    const known = t(`cam-ctl-${c.name}`);
    const label = known === `cam-ctl-${c.name}` ? c.name : known;
    const value = h("output", {}, c.auto ? t("cam-auto-short") : String(c.value));
    const range = h("input", { type: "range", min: c.min, max: c.max, step: Math.max(1, c.step), value: c.value, "data-testid": `cam-ctl-${c.name}`, "data-command": "camera.control_set", title: label, "aria-label": label });
    range.addEventListener("input", () => (value.textContent = range.value));
    range.addEventListener("change", () => void this.setControl(c, Number(range.value), false));
    const auto = c.auto === null ? null : h("input", { type: "checkbox", checked: c.auto, "data-testid": `cam-auto-${c.name}`, "data-command": "camera.control_set", title: t("cam-auto.title") });
    auto?.addEventListener("change", () => void this.setControl(c, Number(range.value), auto.checked));
    return h("div", { class: "cam-control" }, h("span", {}, label), range, value, auto ? h("label", { class: "td-check" }, auto, h("span", {}, t("cam-auto"))) : null);
  }

  private pictureTab(): (Node | null)[] {
    const c = this.cam()!;
    const presets = Object.keys(c.presets);
    return [
      c.lens ? this.check("flat", "camera.capture", this.flat, (v) => (this.flat = v)) : null,
      ...(this.controls === null ? [h("p", { class: "muted" }, t("cam-waiting"))] : this.controls.length ? this.controls.map((x) => this.control(x)) : [h("p", { class: "muted", "data-testid": "cam-no-controls" }, t("cam-no-controls"))]),
      this.controls?.length
        ? h("fieldset", { class: "td-group" }, h("legend", {}, t("cam-presets")),
          ...presets.map((p, i) => h("div", { class: "cam-preset" }, h("span", { class: "grow" }, p),
            h("button", { type: "button", "data-testid": `cam-preset-apply-${i}`, "data-command": "camera.preset_apply", title: t("cam-preset-apply.title"), disabled: this.busy, onclick: () => void this.presetDo("camera.preset_apply", p) }, t("cam-preset-apply")),
            h("button", { type: "button", "data-testid": `cam-preset-remove-${i}`, "data-command": "camera.preset_remove", title: t("cam-preset-remove.title"), "aria-label": t("cam-preset-remove.title"), disabled: this.busy, onclick: () => void this.presetDo("camera.preset_remove", p) }, "×"))),
          this.text("preset", "camera.preset_save", this.preset, (v) => (this.preset = v)),
          h("div", { class: "row" }, this.button("preset-save", "camera.preset_save", () => void this.presetDo("camera.preset_save", this.preset))))
        : null,
      h("div", { class: "row" },
        this.button("shot-raw", "camera.capture_save", () => void this.savePng("camera.capture_save", { camera: c.name, rectified: false }, `${c.name}.png`)),
        this.button("shot-flat", "camera.capture_save", () => void this.savePng("camera.capture_save", { camera: c.name, rectified: true }, `${c.name}.png`), { disabled: !c.lens && !c.alignment })),
    ];
  }

  private lensTab(): (Node | null)[] {
    const c = this.cam()!;
    const p = this.pattern;
    const q = c.lens?.quality;
    const tags = p.kind === "apriltag";
    return [
      h("p", { class: "muted" }, t("cam-lens-hint")),
      this.select("pattern", "camera.pattern", p.kind, ["chessboard", "dots", "apriltag"], (v) => {
        Object.assign(p, { kind: v, cols: "", rows: "", step: "" });
        this.render();
      }),
      h("div", { class: "cam-three" },
        this.text("cols", "camera.pattern", p.cols, (v) => (p.cols = v), { decimal: true, placeholder: tags ? "6" : "10" }),
        this.text("rows", "camera.pattern", p.rows, (v) => (p.rows = v), { decimal: true, placeholder: tags ? "4" : "7" }),
        this.text("step", "camera.pattern", p.step, (v) => (p.step = v), { decimal: true, unit: "mm", placeholder: tags ? "30" : "20" })),
      h("div", { class: "row" },
        this.button("pattern-draw", "camera.pattern", () => this.guard(() => this.drawPattern("camera.pattern", this.patternParams()))),
        this.button("view-add", "camera.calibrate_add", () => this.guard(() => this.addView()), { cls: "primary" })),
      h("p", { "data-testid": "cam-views" }, t("cam-views", { views: c.views })),
      this.select("model", "camera.calibrate_solve", this.model, ["auto", "standard", "fisheye"], (v) => (this.model = v)),
      h("div", { class: "row" },
        this.button("views-clear", "camera.calibrate_clear", () => void this.act("camera.calibrate_clear", { camera: c.name }, () => void (this.found = null)), { disabled: !c.views }),
        this.button("solve", "camera.calibrate_solve", () => this.solve(), { disabled: c.views < 3 })),
      c.lens
        ? h("div", { class: `cam-quality ${q?.grade ?? ""}`, "data-testid": "cam-quality" },
          h("strong", {}, q ? t(`cam-grade-${q.grade}`) : t("cam-grade-unknown")),
          q ? h("span", {}, t("cam-quality", { rms: local(q.rms), max: local(q.max), coverage: Math.round(q.coverage * 100), tilt: Math.round(q.tilt), views: q.views })) : null,
          q && q.grade !== "good" ? h("span", {}, t("cam-quality-hint")) : null,
          this.button("lens-clear", "camera.calibrate_clear", () => void this.act("camera.calibrate_clear", { camera: c.name, lens: true })))
        : h("p", { class: "muted" }, t("cam-lens-none")),
    ];
  }

  private alignTab(): (Node | null)[] {
    const c = this.cam()!;
    const marks = this.data.targets?.marks ?? [];
    const set = this.clicks.filter(Boolean).length;
    const a = c.alignment;
    return [
      h("ol", { class: "cam-steps" }, ...[1, 2, 3].map((n) => h("li", {}, t(`cam-align-step-${n}`)))),
      h("div", { class: "row" }, this.button("sheet", "camera.pattern_bed", () => void this.drawPattern("camera.pattern_bed", {}))),
      h("div", { class: "row" },
        this.button("align-auto", "camera.align_auto", () => void this.act("camera.align_auto", { camera: c.name }, this.aligned), { cls: "primary" }),
        this.button("photo", "camera.capture", () => void this.takePhoto(), { disabled: !marks.length })),
      this.photo
        ? h("fieldset", { class: "td-group" }, h("legend", {}, t("cam-points")),
          h("p", { "data-testid": "cam-next" }, t("cam-next", { n: this.current + 1, x: local(marks[this.current][0], 1), y: local(marks[this.current][1], 1) })),
          h("div", { class: "cam-grid" }, ...marks.map((m, i) =>
            h("button", {
              type: "button", "data-testid": `cam-mark-${i}`, "data-command": "camera.align", title: t("cam-mark.title", { x: local(m[0], 1), y: local(m[1], 1) }), "aria-pressed": String(i === this.current), class: this.clicks[i] ? "set" : "",
              onclick: () => {
                this.current = i;
                this.render();
              },
            }, String(i + 1)))),
          this.select("zoom", "camera.align", String(this.zoom), ["1", "2", "4"].map((v) => ({ value: v, label: `${v}×` })), (v) => {
            this.zoom = Number(v);
            this.render();
          }),
          h("div", { class: "row" },
            this.button("photo-cancel", "camera.align", () => {
              this.photo = null;
              this.render();
            }),
            this.button("align", "camera.align", () => this.alignPoints(), { cls: "primary", disabled: set < 4 })))
        : null,
      a
        ? h("div", { class: "cam-quality", "data-testid": "cam-alignment" },
          h("strong", {}, t(`cam-method-${a.method}`)),
          h("span", {}, a.max === null ? t("cam-aligned-blind") : t("cam-aligned", { rms: local(a.rms ?? 0), max: local(a.max) })),
          this.button("align-clear", "camera.align_clear", () => void this.act("camera.align_clear", { camera: c.name })))
        : h("p", { class: "muted" }, t("cam-align-none")),
      c.lens ? null : h("p", { class: "cam-warn" }, t("cam-warn-no_lens")),
    ];
  }

  private slider(id: string, value: number, max: number, step: number, show: (v: number) => string, set: (v: number) => void) {
    const out = h("output", {}, show(value));
    const el = h("input", { type: "range", min: 0, max, step, value, "data-testid": `cam-${id}`, "data-command": "camera.overlay_set", title: t(`cam-${id}.title`), "aria-label": t(`cam-${id}`) });
    el.addEventListener("input", () => (out.textContent = show(Number(el.value))));
    el.addEventListener("change", () => set(Number(el.value)));
    return h("div", { class: "cam-control" }, h("span", {}, t(`cam-${id}`)), el, out);
  }

  private overlayTab(): (Node | null)[] {
    const o = this.data.overlay;
    const head = this.data.cameras.find((c) => c.active && c.on_head && c.alignment);
    const ready = this.data.cameras.filter((c) => c.active && c.in_overlay && c.alignment);
    return [
      h("p", { class: "muted", "data-testid": "cam-overlay-state" }, o.present ? t("cam-overlay-from", { names: o.cameras.join(", ") }) : t(ready.length ? "cam-overlay-ready" : "cam-overlay-need")),
      this.text("height", "camera.overlay_update", this.height, (v) => (this.height = v), { decimal: true, unit: "mm", placeholder: "0" }),
      h("div", { class: "row" }, this.button("overlay-update", "camera.overlay_update", () => this.guard(() => {
        const height = this.number("height", this.height);
        void this.act("camera.overlay_update", height === null ? {} : { height }, () => t("cam-overlay-done"));
      }), { cls: "primary", disabled: !ready.length })),
      ...(head
        ? [h("p", { class: "muted" }, t("cam-scan-hint")),
          h("div", { class: "row" },
            this.button("scan", "camera.scan_start", () => this.guard(() => {
              this.number("height", this.height);
              void this.scan(head.name);
            }), { disabled: this.scanning }),
            this.button("scan-stop", "device.jog_cancel", () => void this.stopScan(), { disabled: !this.scanning }))]
        : []),
      this.check("visible", "camera.overlay_set", o.visible, (v) => this.look({ visible: v })),
      this.slider("opacity", o.opacity, 1, 0.05, (v) => `${Math.round(v * 100)}%`, (v) => this.look({ opacity: v })),
      this.slider("blur", o.blur, 10, 0.5, (v) => `${local(v, 1)} mm`, (v) => this.look({ blur: v })),
      h("div", { class: "row" },
        this.button("overlay-clear", "camera.overlay_clear", () => void this.act("camera.overlay_clear", {}), { disabled: !o.present }),
        this.button("overlay-save", "camera.overlay_save", () => void this.savePng("camera.overlay_save", {}, "stol.png"), { disabled: !o.present })),
    ];
  }

  protected view(): (Node | string)[] {
    const c = this.cam();
    const tab = c ? this.tab : "source";
    const views: Record<Tab, () => (Node | null)[]> = { source: () => this.sourceTab(), picture: () => this.pictureTab(), lens: () => this.lensTab(), align: () => this.alignTab(), overlay: () => this.overlayTab() };
    return [
      h("div", { class: "cam-body" },
        this.list(),
        this.stage(),
        h("div", { class: "cam-side" },
          h("div", { class: "cam-tabs", role: "tablist" }, ...TABS.map((x) =>
            h("button", {
              type: "button", role: "tab", "data-testid": `cam-tab-${x}`, "data-command": "camera.open", title: t(`cam-tab-${x}.title`), "aria-selected": String(x === tab), disabled: !c && x !== "source",
              onclick: () => {
                this.tab = x;
                this.mosaic = false;
                this.message = this.error = "";
                if (x === "picture" && this.controls === null) void this.loadControls();
                this.render();
              },
            }, t(`cam-tab-${x}`)))),
          h("div", { class: "cam-panel", "data-scroll": "panel" }, ...views[tab]().filter((x): x is Node => x !== null)))),
      this.errorLine(),
      h("p", { class: "muted mat-message", role: "status", "data-testid": "cam-message" }, this.message),
      h("div", { class: "row" }, h("span", { class: "muted grow" }, t("cam-safety")), this.button("close", "camera.close", () => this.host.exec("camera.close"))),
    ];
  }
}
