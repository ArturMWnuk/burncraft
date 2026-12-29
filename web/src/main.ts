// BurnCraft GUI — punkt wejścia. Stan dokumentu żyje w hoście (bc-host);
// frontend tylko go wyświetla i wywołuje polecenia z rejestru.

import "./style.css";
import { toolCursor } from "./cursors";
import { confirmDialog, DialogHost, keyCombo, openSettings, openShortcuts, pageDialog } from "./dialogs";
import { h } from "./dom";
import { fileDialog, FileType, rememberFile } from "./filedialog";
import { inRect, pick } from "./hit";
import { setLang, t } from "./i18n";
import { icon } from "./icons";
import { fmtLen, getUnit, setUnit } from "./units";
import { Machine, MachineHost, START_COLOR, STOP_COLOR } from "./machine";
import { NodeHost, NodeTool } from "./nodeedit";
import { disabledTransformFields, Panels, transformFields, TransformState } from "./panels";
import { DEFAULT_LAYOUT, Dock, Layout, ToolbarDef, ToolbarHost, Toolbars } from "./toolbars";
import { EraserTool, Host2, LassoTool, TrimTool, TwoPointTool, WarpTool } from "./tools2";
import { link, Renderer, setCanvasTheme, THEME } from "./renderer";
import { Preview, PreviewHost } from "./preview";
import { LayerSettings } from "./layersettings";
import { DriverFiles, FilesHost } from "./files";
import { MaterialsDialog } from "./materials";
import { MaterialTestDialog } from "./mattest";
import { IMAGE_EXT, ImagesDialog } from "./images";
import { TraceDialog } from "./trace";
import { FontManager, FontManagerHost } from "./fontmanager";
import { CodeDialog } from "./codedialog";
import { BedImage } from "./bedimage";
import { CameraDialog } from "./cameradialog";
import { PncDialog } from "./pncdialog";
import { RotaryDialog } from "./rotarydialog";
import { StockDialog } from "./stockdialog";
import { LibraryDialog } from "./librarydialog";
import { DataDialog } from "./datadialog";
import { TextDialog } from "./textdialog";
import { saveStyle, TextTool, TextToolHost } from "./texttool";
import { ImageTiles } from "./tiles";
import { DRILL_EXT, GERBER_EXT, PcbDialog, PcbHost } from "./pcb";
import { Rpc, RpcError } from "./rpc";
import { drawRulers } from "./rulers";
import { Scene, selectionBox } from "./scene";
import { loadSnap, saveSnap, snap, SNAP_PX, SnapOptions, SnapResult, SnapSettings } from "./snap";
import { LineTool, loadOptions, saveOptions, SelectTool, ShapeTool, Tool, ToolHost, ToolOptions } from "./tools";
import { Rect, View } from "./view";

interface CommandInfo {
  id: string;
  /** "document" | "workbench" | "window" — polecenia okna wykonuje to okno. */
  executor?: string;
  title: string;
  shortcut: string | null;
  params_schema: { required?: string[] };
}

type Drag =
  | { kind: "move"; ids: number[]; start: [number, number]; offset: [number, number]; moved: boolean }
  | { kind: "pan"; last: [number, number] }
  | { kind: "marquee"; start: [number, number]; rect: Rect; add: boolean };

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

/** Pasek tworzenia: id narzędzia (ikona o tej samej nazwie; opis z tłumaczeń `tool-<id>`). */
const TOOLS = ["select", "line", "node", "lasso", "trim", "eraser", "rotate2", "scale2", "warp", "rect", "ellipse", "polygon", "star", "text"];

/** Zakładki panelu bocznego i ich ikony. */
const PANEL_TABS = { project: "project", machine: "machine", document: "history" } as const;
type PanelTab = keyof typeof PANEL_TABS;
const TAB_KEY = "bc.panelTab";

/** Typy plików okna plików; polecenie rejestru wykonuje zapis albo odczyt. */
const PROJECT_EXT = ["bcraft", "bcraft-template", "lbrn2", "lbrn"];
const PDF_EXT = ["pdf", "ai"];
const IMPORT_EXT = ["svg", ...PDF_EXT, "dxf", "plt", "hpgl", "hpg", "lbrn2", "lbrn", "gcode", "gc", "nc", "ngc", "stl", "obj"];

const SNAP_LABELS: (keyof SnapSettings)[] = ["grid", "nodes", "mids", "centers", "edges", "align"];

/** Narzędzia ukryte w trybie początkującego (REQ-03-051). */
const ADVANCED_TOOLS = new Set(["node", "trim", "eraser", "warp", "rotate2", "scale2"]);

class App implements ToolHost, NodeHost, Host2, DialogHost, ToolbarHost, MachineHost, PreviewHost, FilesHost, PcbHost, FontManagerHost, TextToolHost {
  rpc = Rpc.fromPage();
  view = new View();
  scene: Scene | null = null;
  commands = new Map<string, CommandInfo>();
  /** Id wykonanych poleceń w kolejności (diagnostyka, testy REQ-01-029). */
  commandLog: string[] = [];
  /** Trwająca długa operacja w hoście (REQ-16-006). */
  private progress: { command: string; fraction: number } | null = null;
  private progressUi?: { root: HTMLElement; bar: HTMLProgressElement; label: HTMLElement; cancel: HTMLElement };
  private canvas = $<HTMLCanvasElement>("canvas");
  /** `null`, gdy przeglądarka nie ma WebGL2 — panele i kanał działają dalej. */
  private renderer = createRenderer(this.canvas);
  /** Kafelki obrazów (REQ-01-024). */
  tiles = this.renderer && new ImageTiles(this.renderer.gl, (m, p) => this.rpc.call(m, p as object), () => this.redraw(), link);
  /** Obraz stołu z kamery (REQ-03-005). */
  bed = this.renderer && new BedImage(this.renderer.gl, (m, p) => this.rpc.call(m, p as object), () => this.redraw(), link);
  /** Punkt odniesienia i blokada proporcji: panel Właściwości i pasek numeryczny. */
  transform: TransformState = { anchor: "bl", lockAspect: true };
  private panels = new Panels($("panels"), this, this.transform);
  /** Okna maszyny: Laser, Przesuń, Konsola, Makra (M2.5). */
  machine = new Machine($("panels"), $("jobbar"), this);
  /** Okno Podgląd (REQ-03-046). */
  preview = new Preview(this);
  layerSettings = new LayerSettings(this);
  /** Okno Lista plików na sterowniku (REQ-03-042). */
  files = new DriverFiles(this);
  pcb = new PcbDialog(this);
  materials = new MaterialsDialog(this);
  materialTest = new MaterialTestDialog(this);
  /** Okno Obraz: dither, korekty, maska, podgląd 1:1 (M4.2). */
  images = new ImagesDialog(this);
  trace = new TraceDialog(this);
  /** Okno Tekst i Menedżer fontów (M4.4). */
  text = new TextDialog(this);
  fontManager = new FontManager(this);
  /** Okna Kod i Dane zmienne (M4.5). */
  codes = new CodeDialog(this);
  /** Biblioteka grafik (REQ-03-044). */
  library = new LibraryDialog(this);
  /** Kamery, kalibracja i nakładka (REQ-03-045). */
  camera = new CameraDialog(this);
  /** Print & Cut i materiał na stole (M5.2). */
  pnc = new PncDialog(this);
  /** Obrotnica, podajnik, środek, mapa wysokości, dwa lasery (M5.3). */
  rotary = new RotaryDialog(this);
  stock = new StockDialog(this);
  data = new DataDialog(this);
  /** Obrysy kerfu w edytorze (REQ-07-029). */
  kerf: { layer: number; object: number; closed: boolean; points: [number, number][] }[] = [];
  private kerfFlat: { points: number[]; closed: boolean }[] = [];
  private toolbars?: Toolbars;
  private drag: Drag | null = null;
  private cursor: [number, number] | null = null;
  private frame = 0;
  private refreshing: Promise<void> | null = null;
  private refreshAgain = false;
  private message = "";
  private connected = false;
  private fitted = false;
  /** Aktywna warstwa dla nowych kształtów (paleta bez zaznaczenia). */
  layer = 0;
  snapSettings: SnapSettings = loadSnap();
  toolOpts: ToolOptions = loadOptions();
  private snapMark: SnapResult | null = null;
  private textTool = new TextTool(this);
  private tools: Record<string, Tool> = {
    select: new SelectTool(),
    line: new LineTool(this),
    node: new NodeTool(this),
    lasso: new LassoTool(this),
    trim: new TrimTool(this),
    eraser: new EraserTool(this),
    rotate2: new TwoPointTool("rotate2", this),
    scale2: new TwoPointTool("scale2", this),
    warp: new WarpTool(this),
    rect: new ShapeTool("rect", this, () => this.toolOpts),
    ellipse: new ShapeTool("ellipse", this, () => this.toolOpts),
    polygon: new ShapeTool("polygon", this, () => this.toolOpts),
    star: new ShapeTool("star", this, () => this.toolOpts),
    text: this.textTool,
  };
  tool: Tool = this.tools.select;
  /** Preferencje interfejsu (PrefStore hosta: ui.lang, ui.theme, ui.units, ui.mode, ui.screen_scale). */
  prefs = { lang: "pl", theme: "dark", units: "mm", mode: "full", screenScale: 1, startColor: START_COLOR, stopColor: STOP_COLOR };
  /** Układ pasków (`ui.toolbars`) i zapisane układy (`ui.toolbar_layouts`). */
  layout: Layout = { ...DEFAULT_LAYOUT };
  layouts: Record<string, Layout> = {};

  get beginner(): boolean {
    return this.prefs.mode === "beginner";
  }

  saveLayout(l: Layout) {
    void this.setPref("ui.toolbars", l);
  }

  /** Paski: id i nazwa (okno Ustawienia). */
  toolbarList(): { id: string; title: string; dock: Dock }[] {
    return (this.toolbars?.ids ?? []).map((id) => ({ id, title: t(`toolbar-${id}`), dock: (this.layout[id] ?? DEFAULT_LAYOUT[id]).dock }));
  }

  setToolbarVisible(id: string, visible: boolean) {
    if (visible) this.toolbars?.moveTo(id, DEFAULT_LAYOUT[id]?.dock ?? "top");
    else this.toolbars?.moveTo(id, "hidden");
  }

  async saveNamedLayout(name: string) {
    await this.setPref("ui.toolbar_layouts", { ...this.layouts, [name]: this.layout });
  }
  /** Okno dialogowe otwarte — skróty aplikacji wyłączone. */
  modal = false;
  /** Geometria obiektów z poprzednich scen (id → obiekt ze skrótem). */
  private sceneCache = new Map<number, Scene["objects"][number]>();
  private sceneOrder = "";
  private sceneLayers = "";
  private treeCache: unknown = [];
  private treeHash = "";
  /** Rozmiar ostatniej odpowiedzi `gui.scene` (pomiar, testy wydajności). */
  sceneBytes = 0;
  /** Obowiązujące skróty z `shortcuts.list` (id polecenia → skrót). */
  private shortcuts = new Map<string, string | null>();

  async start() {
    if (!this.renderer) this.message = t("app-webgl-missing");
    window.matchMedia?.("(prefers-color-scheme: dark)").addEventListener?.("change", () => this.applyTheme());
    this.rpc.onState = (c) => {
      this.connected = c;
      this.status();
    };
    this.rpc.on("doc.changed", () => this.refresh());
    // pasek postępu operacji dłuższych niż 100 ms (REQ-16-006)
    this.rpc.on("gui.progress", (p: { command: string; fraction: number; done: boolean }) => {
      this.progress = p.done ? null : { command: p.command, fraction: p.fraction };
      this.status();
    });
    this.rpc.handle("ui.screenshot", () => ({ png: this.screenshot() }));
    // polecenia okna wywołane przez agenta MCP albo inny klient (REQ-01-029)
    this.rpc.handle("ui.execute", (p: any) => this.windowExec(String(p?.id), p?.params ?? {}));
    this.bindCanvas();
    this.bindRulers();
    this.bindKeys();
    this.showPanel(this.savedPanel());
    new ResizeObserver(() => this.resize()).observe($("workspace"));
    this.resize();
    try {
      await this.rpc.connect();
    } catch (e) {
      this.message = String((e as Error).message);
      this.status();
      return;
    }
    await this.rpc.call("hello", { role: "window" });
    const { commands } = await this.rpc.call<{ commands: CommandInfo[] }>("gui.commands");
    for (const c of commands) this.commands.set(c.id, c);
    await this.loadPrefs();
    await this.refresh();
    await this.machine.reload();
  }

  // ---------- panel boczny: zakładki ----------

  private savedPanel(): PanelTab {
    try {
      const v = localStorage.getItem(TAB_KEY) ?? "";
      if (v in PANEL_TABS) return v as PanelTab;
    } catch {
      // bez pamięci przeglądarki
    }
    return "project";
  }

  /** Polecenie okna `panel.show`: Projekt, Maszyna albo Dokument. */
  private showPanel(tab: PanelTab) {
    $("panels").dataset.tab = tab;
    $("panels").scrollTop = 0;
    try {
      localStorage.setItem(TAB_KEY, tab);
    } catch {
      // tylko wygoda
    }
    $("side-tabs").replaceChildren(...(Object.keys(PANEL_TABS) as PanelTab[]).map((k) =>
      h("button", { role: "tab", "aria-selected": String(k === tab), "data-testid": `side-tab-${k}`, "data-command": "panel.show", title: t(`side-${k}.title`),
        onclick: () => this.exec("panel.show", { tab: k }) }, icon(PANEL_TABS[k]), t(`side-${k}`))));
  }

  // ---------- powiadomienia o błędach ----------

  private noticeTimer = 0;

  /** Błąd: pasek stanu i powiadomienie nad obszarem roboczym (znika samo po 10 s). */
  fail(message: string) {
    this.message = message;
    this.status();
    const el = $("notice");
    const close = () => {
      clearTimeout(this.noticeTimer);
      el.hidden = true;
    };
    el.replaceChildren(icon("warning"), h("span", {}, message),
      h("button", { class: "icon", "data-testid": "notice-close", title: t("dialog-close"), "aria-label": t("dialog-close"), onclick: close }, icon("x")));
    el.hidden = false;
    clearTimeout(this.noticeTimer);
    this.noticeTimer = window.setTimeout(close, 10_000);
  }

  // ---------- pliki ----------

  private get currentDoc() {
    return this.scene?.docs[this.scene.active];
  }

  /** Nowy dokument w nowej zakładce — niezapisana praca zostaje w poprzedniej. */
  private async newDocument() {
    await this.run("doc.new");
  }

  /** Akcje plikowe z paska i skrótów; ścieżkę wybiera okno plików. */
  private async fileAction(id: string, as = false) {
    if (this.modal || !this.scene) return;
    const doc = this.currentDoc;
    if (id === "file.save" && !as && doc?.path) {
      await this.run("file.save");
      return;
    }
    const type = (key: string, ext: string[]): FileType => ({ label: `${t(key)} (${ext.map((x) => `.${x}`).join(", ")})`, ext });
    const name = (doc?.name || t("file-default-name")).replace(/[\\/:*?"<>|]+/g, "_");
    const base = { command: id, name };
    const o = {
      "file.open": { ...base, name: "", title: t("file-title-open"), action: t("file-do-open"), save: false, types: [type("file-type-project", PROJECT_EXT)] },
      "file.import": { ...base, name: "", title: t("file-title-import"), action: t("file-do-import"), save: false, types: [{ label: t("file-type-any"), ext: [...IMPORT_EXT, ...IMAGE_EXT, ...GERBER_EXT, ...DRILL_EXT] }, type("file-type-drawing", IMPORT_EXT), type("file-type-image", IMAGE_EXT), { label: `${t("file-type-pcb")} (.gbr, .gtl, .gbl, .drl…)`, ext: [...GERBER_EXT, ...DRILL_EXT] }] },
      "file.save": { ...base, title: t("file-title-save"), action: t("file-do-save"), save: true, types: [type("file-type-project", ["bcraft"])] },
      "file.export": { ...base, title: t("file-title-export"), action: t("file-do-export"), save: true,
        types: [type("file-type-svg", ["svg"]), type("file-type-pdf", ["pdf"]), type("file-type-dxf", ["dxf"]), type("file-type-hpgl", ["plt"])] },
      "gcode.export": { ...base, title: t("file-title-gcode"), action: t("file-do-export"), save: true, types: [type("file-type-gcode", ["gcode", "nc", "gc"])] },
    }[id];
    if (!o) return;
    const path = await fileDialog(this, o);
    if (!path) return;
    if (id === "file.open") return this.openFile(path);
    // warstwa Gerber: okno PCB proponuje negatyw do wypalania farby albo zwykły import
    if (id === "file.import" && GERBER_EXT.includes(path.split(".").pop()!.toLowerCase())) {
      this.exec("pcb.open", { path });
      return;
    }
    const params: { path: string; page?: number } = { path };
    if (id === "file.import" && PDF_EXT.includes(path.split(".").pop()!.toLowerCase())) {
      const r = (await this.run("file.pdf_pages", { path })) as { pages: number } | undefined;
      if (r === undefined) return;
      if (r.pages > 1) {
        const page = await pageDialog(r.pages);
        if (page === null) return;
        params.page = page;
      }
    }
    const r = await this.run(id, params);
    if (r !== undefined && id === "file.save") rememberFile(path);
    await this.refresh();
  }

  /** Otwiera plik; bieżący dokument z zawartością zostaje w swojej zakładce. */
  private async openFile(path: string) {
    const doc = this.currentDoc;
    const keep = !!doc && (doc.dirty || !!doc.path || (this.scene?.objects.length ?? 0) > 0);
    if (keep) await this.run("doc.new");
    const r = await this.run("file.open", { path });
    if (r !== undefined) {
      rememberFile(path);
      this.fitted = false;
    } else if (keep) {
      // nieudane otwarcie nie zostawia pustej zakładki
      await this.rpc.execute("doc.close", { force: true }).catch(() => undefined);
    }
    await this.refresh();
  }

  /** Położenie głowicy zmieniło się (REQ-03-004). */
  onHead() {
    this.redraw();
  }

  /** Znacznik głowicy na kanwie (diagnostyka, testy). */
  headMarker(): [number, number] | null {
    return this.machine.head;
  }

  /** Kontury obiektów ze sceny (odniesienie kerfu w podglądzie). */
  designOutlines(ids: number[]): { points: number[]; closed: boolean }[] {
    const set = new Set(ids);
    const out: { points: number[]; closed: boolean }[] = [];
    for (const o of this.scene?.objects ?? []) {
      if (set.has(o.id)) o.polylines.forEach((p, i) => out.push({ points: p, closed: o.closed[i] ?? false }));
    }
    return out;
  }

  /** Wybrane urządzenie (okno plików na sterowniku). */
  get deviceName(): string | null {
    return this.machine.device;
  }

  async afterRun() {
    await this.machine.poll();
  }

  async startFrom(segment: number) {
    await this.machine.startFrom(segment);
  }

  /** Obrysy kerfu warstw z kerfem (REQ-07-029). */
  private async loadKerf() {
    try {
      const r = await this.rpc.execute<{ outlines: App["kerf"] }>("plan.kerf", {});
      this.kerf = r.outlines;
    } catch {
      this.kerf = [];
    }
    this.kerfFlat = this.kerf.map((k) => ({ points: k.points.flat(), closed: k.closed }));
    this.redraw();
  }

  // ---------- preferencje: język, motyw, jednostki, skróty ----------

  /** Wczytuje preferencje z hosta i stosuje je (także po zmianie z zewnątrz). */
  async loadPrefs() {
    try {
      const r = await this.rpc.execute<{ value: any }>("prefs.get", {});
      const ui = r?.value?.ui ?? {};
      this.prefs = {
        lang: typeof ui.lang === "string" ? ui.lang : navigator.language?.startsWith("pl") === false ? "en" : "pl",
        theme: typeof ui.theme === "string" ? ui.theme : "dark",
        units: typeof ui.units === "string" ? ui.units : "mm",
        mode: typeof ui.mode === "string" ? ui.mode : "full",
        screenScale: validScale(ui.screen_scale),
        startColor: validColor(ui.start_color, START_COLOR),
        stopColor: validColor(ui.stop_color, STOP_COLOR),
      };
      this.machine.applyPrefs(ui);
      this.layout = ui.toolbars && typeof ui.toolbars === "object" ? { ...DEFAULT_LAYOUT, ...ui.toolbars } : { ...DEFAULT_LAYOUT };
      this.layouts = ui.toolbar_layouts && typeof ui.toolbar_layouts === "object" ? ui.toolbar_layouts : {};
    } catch {
      // host bez magazynu preferencji — wartości domyślne
    }
    await this.reloadShortcuts();
    this.applyPrefs();
  }

  async setPref(key: string, value: unknown) {
    await this.rpc.execute("prefs.set", { key, value });
    const k = key.replace(/^ui\./, "");
    if (k === "toolbars") this.layout = value && typeof value === "object" ? { ...DEFAULT_LAYOUT, ...(value as Layout) } : { ...DEFAULT_LAYOUT };
    else if (k === "toolbar_layouts") this.layouts = (value as Record<string, Layout>) ?? {};
    else if (k === "screen_scale") this.prefs.screenScale = validScale(value);
    else if (k === "start_color") this.prefs.startColor = validColor(value, START_COLOR);
    else if (k === "stop_color") this.prefs.stopColor = validColor(value, STOP_COLOR);
    else if (k === "lang" || k === "theme" || k === "units" || k === "mode") this.prefs[k] = String(value);
    this.applyPrefs();
  }

  async reloadShortcuts() {
    try {
      const r = await this.rpc.execute<{ commands: { id: string; shortcut: string | null }[] }>("shortcuts.list");
      this.shortcuts = new Map(r.commands.map((c) => [c.id, c.shortcut]));
    } catch {
      this.shortcuts = new Map([...this.commands.values()].map((c) => [c.id, c.shortcut]));
    }
    this.buildToolbar();
  }

  private applyPrefs() {
    setLang(this.prefs.lang);
    setUnit(this.prefs.units);
    this.view.calibration = this.prefs.screenScale;
    this.applyTheme();
    document.documentElement.dataset.mode = this.beginner ? "beginner" : "full";
    if (this.beginner && ADVANCED_TOOLS.has(this.tool.id)) this.tool = this.tools.select;
    this.panels.retranslate();
    this.machine.setColors(this.prefs.startColor, this.prefs.stopColor);
    this.machine.retranslate();
    this.showPanel($("panels").dataset.tab as PanelTab);
    this.files.retranslate();
    this.pcb.retranslate();
    this.materials.retranslate();
    this.materialTest.retranslate();
    this.images.retranslate();
    this.trace.retranslate();
    this.text.retranslate();
    this.fontManager.retranslate();
    this.codes.retranslate();
    this.library.retranslate();
    this.camera.retranslate();
    this.pnc.retranslate();
    this.rotary.retranslate();
    this.renderModes();
    this.stock.retranslate();
    this.renderCorrection();
    this.data.retranslate();
    this.buildToolbar();
    if (this.scene) {
      this.panels.update(this.scene);
      this.renderTabs(this.scene);
    }
    this.redraw();
  }

  /** Motyw ciemny / jasny / systemowy (REQ-03-016). */
  private applyTheme() {
    const system = window.matchMedia?.("(prefers-color-scheme: dark)").matches ?? true;
    const dark = this.prefs.theme === "dark" || (this.prefs.theme !== "light" && system);
    document.documentElement.dataset.theme = dark ? "dark" : "light";
    setCanvasTheme(!dark);
    // kolory warstw na kanwie zależą od tła motywu
    this.uploadScene();
    this.redraw();
  }

  /** Polecenie z rejestru zwracające błąd (okna dialogowe). */
  call<T = any>(id: string, params: unknown = {}): Promise<T> {
    this.commandLog.push(id);
    return this.rpc.execute<T>(id, params);
  }

  /**
   * Akcja użytkownika (REQ-01-029): polecenie okna wykonuje się tutaj, pozostałe
   * w hoście. Błąd trafia na pasek stanu.
   */
  exec(id: string, params: unknown = {}): unknown {
    if (this.commands.get(id)?.executor !== "window") return this.run(id, params);
    try {
      const r = this.windowExec(id, params);
      this.message = "";
      this.status();
      return r;
    } catch (e) {
      this.fail(t("msg-cmd-error", { title: this.commands.get(id)?.title ?? id, error: String((e as Error).message ?? e) }));
      return undefined;
    }
  }

  /** Wykonuje polecenie okna z rejestru; niepoprawne parametry = wyjątek. */
  windowExec(id: string, params: any): unknown {
    const f = this.windowHandlers[id];
    if (!f || this.commands.get(id)?.executor !== "window") throw new Error(`${id} nie jest poleceniem okna`);
    this.commandLog.push(id);
    const r = f(params && typeof params === "object" ? params : {});
    this.redraw();
    return r;
  }

  private viewState() {
    this.measure();
    const v = this.view;
    return { cx: v.cx, cy: v.cy, zoom: v.zoomPercent, visible: v.visible() };
  }

  /** Wykonawcy poleceń okna (opis i schematy w rejestrze: `bc-commands/src/window.rs`). */
  private windowHandlers: Record<string, (p: any) => unknown> = {
    "view.zoom": (p) => {
      const f = Number(p.factor);
      if (!(Number.isFinite(f) && f > 0)) throw new Error("factor musi być > 0");
      this.measure();
      const at = Array.isArray(p.at) ? this.view.toScreen(finite(p.at[0]), finite(p.at[1])) : [this.view.width / 2, this.view.height / 2];
      this.view.zoomAt(at[0], at[1], f);
      return this.viewState();
    },
    "view.pan": (p) => {
      this.view.cx -= finite(p.dx);
      this.view.cy -= finite(p.dy);
      return this.viewState();
    },
    "view.zoom_page": () => {
      this.zoomPage();
      return this.viewState();
    },
    "view.zoom_selection": () => {
      this.zoomSelection();
      return this.viewState();
    },
    "view.actual_size": () => {
      this.view.actualSize();
      return this.viewState();
    },
    "view.get": () => this.viewState(),
    "tool.select": (p) => {
      const id = String(p.tool);
      if (!this.tools[id] || (this.beginner && ADVANCED_TOOLS.has(id))) throw new Error(`narzędzie ${id} nie istnieje albo jest niedostępne`);
      this.setTool(id);
      return { tool: id };
    },
    "tool.set_option": (p) => {
      const v = p.value;
      const int = (min: number) => Number.isInteger(v) && v >= min && v <= 1000;
      const ok: Record<string, boolean> = {
        sides: int(3),
        points: int(2),
        ratio: typeof v === "number" && v > 0 && v < 1,
        eraserWidth: typeof v === "number" && v > 0 && v <= 1000,
        warpMode: v === "4" || v === "mesh" || v === "envelope",
      };
      if (!ok[p.key]) throw new Error(`niepoprawna opcja ${p.key} = ${JSON.stringify(v)}`);
      this.toolOpts = { ...this.toolOpts, [p.key]: v };
      saveOptions(this.toolOpts);
      this.toolbars?.render();
      return {};
    },
    "snap.set": (p) => {
      if (!SNAP_LABELS.includes(p.key) || typeof p.enabled !== "boolean") throw new Error("snap.set: key i enabled");
      this.snapSettings = { ...this.snapSettings, [p.key]: p.enabled };
      saveSnap(this.snapSettings);
      this.toolbars?.render();
      return {};
    },
    "layer.set_active": (p) => {
      const l = p.layer;
      if (!Number.isInteger(l) || l < 0 || l > 255) throw new Error("layer: 0–255");
      this.layer = l;
      if (this.scene) this.panels.update(this.scene);
      return {};
    },
    "transform.set_anchor": (p) => {
      if (!["tl", "tc", "tr", "cl", "cc", "cr", "bl", "bc", "br"].includes(p.anchor)) throw new Error("anchor: tl…br");
      this.transform.anchor = p.anchor;
      this.onTransformState();
      return {};
    },
    "transform.lock_aspect": (p) => {
      if (typeof p.locked !== "boolean") throw new Error("locked: true/false");
      this.transform.lockAspect = p.locked;
      this.onTransformState();
      return {};
    },
    "panel.show": (p) => {
      if (!(p.tab in PANEL_TABS)) throw new Error("tab: project | machine | document");
      this.showPanel(p.tab);
      return {};
    },
    "job.cancel": () => {
      // gui.cancel omija kolejkę hosta zajętą przez anulowane polecenie
      void this.rpc.call("gui.cancel");
      return {};
    },
    "preview.open": (p) => this.preview.open(p),
    "preview.close": () => this.preview.close(),
    "layer.settings_open": (p) => this.layerSettings.open(p),
    "layer.settings_close": () => this.layerSettings.close(),
    "files.open": () => this.files.open(),
    "files.close": () => this.files.close(),
    "pcb.open": (p) => this.pcb.open(p),
    "pcb.close": () => this.pcb.close(),
    "material.open": (p) => this.materials.open(p),
    "material.close": () => this.materials.close(),
    "images.open": () => this.images.open(),
    "images.close": () => this.images.close(),
    "trace.open": () => this.trace.open(),
    "trace.close": () => this.trace.close(),
    "text.open": () => (this.textTool.leave(), this.text.open()),
    "text.close": () => this.text.close(),
    "code.open": () => (this.textTool.leave(), this.codes.open()),
    "code.close": () => this.codes.close(),
    "library.open": () => (this.textTool.leave(), this.library.open()),
    "library.close": () => this.library.close(),
    "camera.open": () => (this.textTool.leave(), this.camera.open()),
    "camera.close": () => this.camera.close(),
    "pnc.open": () => (this.textTool.leave(), this.pnc.open()),
    "pnc.close": () => this.pnc.close(),
    "rotary.open": (p) => (this.textTool.leave(), this.rotary.open(p)),
    "rotary.close": () => this.rotary.close(),
    "stock.open": () => (this.textTool.leave(), this.stock.open()),
    "stock.close": () => this.stock.close(),
    "data.open": () => (this.textTool.leave(), this.data.open()),
    "data.close": () => this.data.close(),
    "font.open": () => (this.textTool.leave(), this.fontManager.open()),
    "font.close": () => (void this.loadFonts(), this.fontManager.close()),
    "test.open": (p) => this.materialTest.open(p),
    "test.close": () => this.materialTest.close(),
    "preview.set": (p) => this.preview.set(p),
    "jog.settings": (p) => this.machine.setJog(p),
    "dialog.open": (p) => {
      if (p.dialog === "settings") openSettings(this);
      else if (p.dialog === "shortcuts") openShortcuts(this);
      else throw new Error("dialog: settings | shortcuts");
      return {};
    },
  };

  /** Polecenie z rejestru; błąd trafia na pasek stanu. */
  async run(id: string, params: unknown = {}): Promise<unknown> {
    this.commandLog.push(id);
    try {
      const r = await this.rpc.execute(id, params);
      this.message = "";
      this.status();
      return r;
    } catch (e) {
      const err = e as RpcError;
      this.fail(t("msg-cmd-error", { title: this.commands.get(id)?.title ?? id, error: err.message }));
      return undefined;
    }
  }

  /** Pobiera scenę; kolejne `doc.changed` w trakcie łączone w jedno odświeżenie. */
  refresh(): Promise<void> {
    if (this.refreshing) {
      this.refreshAgain = true;
      return this.refreshing;
    }
    this.refreshing = (async () => {
      do {
        this.refreshAgain = false;
        // scena przyrostowa: bez geometrii obiektów o znanym skrócie (REQ-16-006)
        const have: Record<string, string> = {};
        for (const [id, o] of this.sceneCache) have[id] = o.hash;
        const s = await this.rpc.call<Scene>("gui.scene", { tolerance: 0.02, have, have_tree: this.treeHash });
        this.sceneBytes = this.rpc.lastBytes;
        // drzewo obiektów przychodzi tylko po zmianie struktury
        const sx = s as Scene & { tree?: unknown; tree_hash?: string };
        if (sx.tree === null || sx.tree === undefined) sx.tree = this.treeCache;
        else this.treeCache = sx.tree;
        this.treeHash = sx.tree_hash ?? "";
        let changed = s.objects.length !== this.sceneCache.size;
        s.objects = s.objects.map((o) => {
          if (o.same) {
            const cached = this.sceneCache.get(o.id);
            if (cached) return cached;
          }
          changed = true;
          return o;
        });
        const order = s.objects.map((o) => o.id).join(",");
        const layersKey = JSON.stringify(s.layers.map((l) => [l.index, l.color, l.show]));
        if (changed || order !== this.sceneOrder || layersKey !== this.sceneLayers) {
          this.sceneCache = new Map(s.objects.map((o) => [o.id, o]));
          this.sceneOrder = order;
          this.sceneLayers = layersKey;
          this.uploadScene(s);
          this.tiles?.sceneChanged();
        }
        this.scene = s;
        this.machine.setScene(s);
        const hint = $("canvas-hint");
        hint.hidden = s.objects.length > 0;
        hint.textContent = t("canvas-hint");
        void this.loadKerf();
        this.preview.refresh();
        this.layerSettings.refresh();
        this.images.refresh();
        this.trace.refresh();
        this.text.refresh();
        this.codes.refresh();
        this.library.refresh();
        this.camera.refresh();
        this.pnc.refresh();
        this.rotary.refresh();
        this.renderModes();
        this.stock.refresh();
        this.renderCorrection();
        this.data.refresh();
        this.panels.update(s);
        this.renderTabs(s);
        this.tool.onScene?.();
        // pasek numeryczny i pasek węzłów zależą od zaznaczenia
        this.toolbars?.render();
        if (!this.fitted && this.view.width > 1) {
          this.fitted = true;
          this.zoomPage();
        }
        this.redraw();
      } while (this.refreshAgain);
    })().finally(() => (this.refreshing = null));
    return this.refreshing;
  }

  redraw() {
    if (this.frame) return;
    this.frame = requestAnimationFrame(() => {
      this.frame = 0;
      this.paint();
    });
  }

  /** Rysuje klatkę natychmiast (zrzut ekranu, testy). */
  paint() {
    this.measure();
    const d = this.drag;
    this.renderer?.draw(this.view, this.scene, {
      dragOffset: d?.kind === "move" ? d.offset : undefined,
      marquee: d?.kind === "marquee" ? d.rect : null,
      preview: [
        ...this.tool.preview(),
        ...(this.snapMark?.guides ?? []),
        ...(this.guideDrag?.at === undefined ? [] : [this.guideLine(this.guideDrag)]),
      ],
      markers: this.tool.markers?.() ?? [],
      snapMark: this.snapMark && this.snapMark.kind !== "none" && this.snapMark.kind !== "grid" ? this.snapMark : null,
      kerf: this.kerfFlat,
      head: this.machine.head,
      tiles: this.tiles,
      bed: this.bed,
    });
    drawRulers($("ruler-top"), $("ruler-left"), this.view, this.cursor);
    this.status();
  }

  /** Stały wskaźnik obrotnicy, podajnika i mapy wysokości: zmieniają ruch maszyny. */
  private renderModes() {
    const box = $("modes");
    const s = this.scene;
    const on = [s?.rotary ? `mode-on-${s.rotary.kind}` : "", s?.height_map ? "mode-on-height" : ""].filter(Boolean);
    box.hidden = !on.length;
    const tab = s?.rotary?.kind ?? "height";
    box.replaceChildren(...(on.length ? [
      h("span", {}, on.map((k) => t(k)).join(" · ")),
      h("button", { type: "button", "data-testid": "modes-open", "data-command": "rotary.open", title: t("modes-open.title"), onclick: () => this.exec("rotary.open", { tab }) }, t("modes-open"))] : []));
  }

  /** Stały wskaźnik, że zadanie jest przesunięte względem projektu. */
  private renderCorrection() {
    const box = $("correction");
    const c = this.scene?.correction;
    box.hidden = !c;
    if (!c) return box.replaceChildren();
    const win = c.origin === "marks" ? "pnc.open" : "stock.open";
    box.replaceChildren(
      h("span", {}, t(`correction-${c.origin}`)),
      h("button", { type: "button", "data-testid": "correction-open", "data-command": win, title: t("correction-open.title"), onclick: () => this.exec(win) }, t("correction-open")),
      h("button", { type: "button", "data-testid": "correction-clear", "data-command": "pnc.clear", title: t("correction-clear.title"), onclick: () => void this.run("pnc.clear") }, t("correction-clear")));
  }

  /** Aktualny rozmiar kanwy (ResizeObserver zgłasza zmianę dopiero w następnej klatce). */
  private measure() {
    const r = this.canvas.getBoundingClientRect();
    const w = Math.max(1, r.width);
    const hgt = Math.max(1, r.height);
    const v = this.view;
    if (v.width > 1 && v.height > 1 && (w !== v.width || hgt !== v.height)) {
      // lewy górny róg zostaje w miejscu: zmiana rozmiaru kanwy (np. zawinięcie
      // paska narzędzi) nie przesuwa rysunku pod kursorem
      const [x0, y1] = v.toWorld(0, 0);
      v.cx = x0 + w / 2 / v.scale;
      v.cy = y1 - hgt / 2 / v.scale;
    }
    v.width = w;
    v.height = hgt;
  }

  private resize() {
    const wasEmpty = this.view.width <= 1 || this.view.height <= 1;
    this.measure();
    // pierwszy rzeczywisty rozmiar kanwy: dopasuj stronę
    if (wasEmpty && this.view.width > 1 && this.scene) this.zoomPage();
    this.paint();
  }

  zoomPage() {
    if (!this.scene) return;
    this.fitted = true;
    this.measure();
    const [w, hgt] = this.scene.workspace;
    this.view.fit([0, 0, w, hgt]);
    this.redraw();
  }

  zoomSelection() {
    const b = this.scene && selectionBox(this.scene);
    this.measure();
    if (b) this.view.fit(b, 48);
    this.redraw();
  }

  /** Zrzut obszaru roboczego z linijkami (REQ-15-026) jako PNG base64. */
  screenshot(): string {
    this.paint();
    const top = $<HTMLCanvasElement>("ruler-top");
    const left = $<HTMLCanvasElement>("ruler-left");
    const out = document.createElement("canvas");
    out.width = left.width + this.canvas.width;
    out.height = top.height + this.canvas.height;
    const g = out.getContext("2d")!;
    g.fillStyle = THEME.ruler.bg;
    g.fillRect(0, 0, out.width, out.height);
    g.drawImage(top, left.width, 0);
    g.drawImage(left, 0, top.height);
    g.drawImage(this.canvas, left.width, top.height);
    return out.toDataURL("image/png").replace(/^data:image\/png;base64,/, "");
  }

  // ---------- narzędzia i przyciąganie ----------

  setTool(id: string) {
    const tool = this.tools[id];
    if (!tool) return;
    if (this.tool !== tool) this.tool.leave?.();
    this.tool = tool;
    if (id === "text") void this.loadFonts();
    this.canvas.style.cursor = toolCursor(tool.id, tool.cursor);
    this.snapMark = null;
    // narzędzie startuje od bieżącego zaznaczenia (wypaczanie, edycja węzłów)
    if (this.scene) tool.onScene?.();
    this.renderToolRow();
    this.redraw();
  }

  // ---------- narzędzie tekstu ----------

  /** Edytowany tekst rysuje podgląd narzędzia, więc jego obiekt znika z kanwy. */
  private uploadScene(s = this.scene) {
    const id = this.textTool.editing;
    if (s) this.renderer?.upload(id === undefined ? s : { ...s, objects: s.objects.filter((o) => o.id !== id) });
  }

  editingChanged() {
    this.uploadScene();
    this.redraw();
  }

  pointer(e: MouseEvent): [number, number] {
    const p = this.local(e);
    return this.view.toWorld(p[0], p[1]);
  }

  textAt([x, y]: [number, number]) {
    const hit = this.scene && pick(this.scene, x, y, 4 / this.view.scale);
    if (hit) return hit.type === "text" ? hit : undefined;
    // między kreskami liter też jest tekst
    return [...(this.scene?.objects ?? [])].reverse().find((o) => o.type === "text" && o.visible && o.bbox && x >= o.bbox[0] && x <= o.bbox[2] && y >= o.bbox[1] && y <= o.bbox[3]);
  }

  hasObject(id: number) {
    return !!this.scene?.objects.some((o) => o.id === id);
  }

  /** Koniec edycji zaczętej dwuklikiem. */
  back() {
    if (this.tool === this.textTool) this.exec("tool.select", { tool: "select" });
  }

  /** Lista fontów do paska opcji narzędzia. */
  private async loadFonts() {
    try {
      this.textTool.fonts = (await this.rpc.execute<{ fonts: { family: string; style: string }[] }>("font.list")).fonts;
      if (this.tool === this.textTool) this.renderToolRow();
    } catch {
      // zostaje bieżący font
    }
  }

  async useFont(family: string, style: string): Promise<boolean> {
    this.textTool.style = { ...this.textTool.style, font: family, style };
    saveStyle(this.textTool.style);
    const sel = new Set(this.scene?.selection ?? []);
    const steps = (this.scene?.objects ?? []).filter((o) => sel.has(o.id) && o.type === "text").map((o) => ({ id: "text.set", params: { id: o.id, font: family, style } }));
    return !steps.length || (await this.batch(steps)) !== undefined;
  }

  pickLayer(index: number) {
    if (this.scene?.selection.length) this.run("object.assign_layer", { layer: index });
    else this.exec("layer.set_active", { layer: index });
  }

  async batch(steps: { id: string; params: unknown }[]): Promise<any> {
    for (const s of steps) this.commandLog.push(s.id);
    try {
      const r = await this.rpc.call("gui.batch", { steps });
      this.message = "";
      return r;
    } catch (e) {
      this.fail(t("msg-batch-error", { error: (e as RpcError).message }));
      return undefined;
    }
  }

  snapWorld(x: number, y: number, opt: SnapOptions = {}): SnapResult {
    return snap(this.scene, this.view, x, y, this.snapSettings, opt);
  }

  selectObjects(ids: number[]) {
    if (this.scene) this.scene.selection = ids;
    this.run("selection.set", { ids });
  }

  refreshTools() {
    this.renderToolRow();
  }

  setToolOpt(key: "eraserWidth" | "warpMode", v: number | string) {
    this.exec("tool.set_option", { key, value: v });
  }

  /** Stan wypaczania (testy, diagnostyka). */
  warpState() {
    const t = this.tools.warp as WarpTool;
    return { grid: t.grid.map((g) => [g[0], g[1]]), cols: t.mode.cols, rows: t.mode.rows, bounds: t.bounds };
  }

  // ---------- prowadnice ręczne (przeciągnięcie z linijki) ----------

  private guideDrag: { axis: "h" | "v"; at?: number } | null = null;

  private guideLine(g: { axis: "h" | "v"; at?: number }): number[] {
    const [w, hgt] = this.scene?.workspace ?? [0, 0];
    return g.axis === "h" ? [0, g.at!, w, g.at!] : [g.at!, 0, g.at!, hgt];
  }

  private bindRulers() {
    const onMove = (e: PointerEvent) => {
      const g = this.guideDrag;
      if (!g) return;
      const r = this.canvas.getBoundingClientRect();
      const [x, y] = this.view.toWorld(e.clientX - r.left, e.clientY - r.top);
      const s = this.snapWorld(x, y);
      g.at = g.axis === "h" ? s.y : s.x;
      this.redraw();
    };
    const onUp = (e: PointerEvent) => {
      const g = this.guideDrag;
      this.guideDrag = null;
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      this.redraw();
      const r = this.canvas.getBoundingClientRect();
      const over = e.clientX >= r.left && e.clientX <= r.right && e.clientY >= r.top && e.clientY <= r.bottom;
      if (!g || g.at === undefined || !over) return;
      const [p0x, p0y, p1x, p1y] = this.guideLine(g);
      this.run("shape.guide", { p0: [p0x, p0y], p1: [p1x, p1y] });
    };
    for (const [id, axis] of [["ruler-top", "h"], ["ruler-left", "v"]] as const) {
      const el = $(id);
      el.style.cursor = axis === "h" ? "ns-resize" : "ew-resize";
      el.title = t("ruler-guide-hint");
      el.addEventListener("pointerdown", (e) => {
        if (e.button !== 0 || !this.scene) return;
        e.preventDefault();
        this.guideDrag = { axis };
        window.addEventListener("pointermove", onMove);
        window.addEventListener("pointerup", onUp);
      });
    }
  }

  /** Stan narzędzia węzłów (testy, diagnostyka). */
  nodeEdit() {
    const t = this.tools.node as NodeTool;
    return { id: t.edited, selected: [...t.selected].sort((a, b) => a - b), contours: t.contours };
  }

  nodeSelect(nodes: number[]) {
    (this.tools.node as NodeTool).select(nodes);
  }

  // ---------- menu kontekstowe ----------

  private menu: HTMLElement | null = null;

  showMenu(clientX: number, clientY: number, items: { action: string; label: string; run: () => void; testid?: string }[]) {
    this.hideMenu();
    const m = h(
      "div",
      { id: "ctxmenu", role: "menu", "data-testid": "ctxmenu", style: `left:${clientX}px;top:${clientY}px` },
      ...items.map((it) =>
        h("button", { role: "menuitem", title: it.label, "data-testid": it.testid ?? `ctx-${it.action}`, onclick: () => {
          this.hideMenu();
          it.run();
        } }, it.label),
      ),
    );
    document.body.append(m);
    // nie wychodź poza okno
    const r = m.getBoundingClientRect();
    if (r.right > window.innerWidth) m.style.left = `${Math.max(0, window.innerWidth - r.width - 4)}px`;
    if (r.bottom > window.innerHeight) m.style.top = `${Math.max(0, window.innerHeight - r.height - 4)}px`;
    this.menu = m;
  }

  private hideMenu() {
    this.menu?.remove();
    this.menu = null;
  }

  pickTolerance(): number {
    return SNAP_PX / this.view.scale;
  }

  async create(id: string, params: Record<string, unknown>) {
    await this.run(id, params);
  }

  /** Przyciąganie w punkcie kanwy (piksele CSS względem kanwy). */
  private snapLocal(sx: number, sy: number, opt: SnapOptions = {}): SnapResult {
    const [x, y] = this.view.toWorld(sx, sy);
    return snap(this.scene, this.view, x, y, this.snapSettings, { extraNodes: this.tool.extraNodes(), ...opt });
  }

  /** Przyciąganie w punkcie strony (testy, diagnostyka). */
  snapAt(clientX: number, clientY: number): SnapResult {
    const r = this.canvas.getBoundingClientRect();
    return this.snapLocal(clientX - r.left, clientY - r.top);
  }

  private local(e: MouseEvent | WheelEvent): [number, number] {
    const r = this.canvas.getBoundingClientRect();
    return [e.clientX - r.left, e.clientY - r.top];
  }

  private bindCanvas() {
    const c = this.canvas;
    c.addEventListener("contextmenu", (e) => e.preventDefault());
    c.addEventListener("wheel", (e) => {
      e.preventDefault();
      const [sx, sy] = this.local(e);
      // gest trackpada „pinch” przychodzi jako wheel z ctrlKey
      const k = Math.exp(-e.deltaY * (e.ctrlKey ? 0.01 : 0.0015));
      this.exec("view.zoom", { factor: k, at: this.view.toWorld(sx, sy) });
    }, { passive: false });
    // gesty dotykowe (REQ-03-019): dwa palce — powiększanie i przesuwanie widoku;
    // jeden palec działa jak lewy przycisk myszy
    const touches = new Map<number, [number, number]>();
    let gesture: { mid: [number, number]; dist: number } | null = null;
    let afterGesture = false;
    const twoFingers = () => {
      const [a, b] = [...touches.values()];
      return { mid: [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2] as [number, number], dist: Math.hypot(b[0] - a[0], b[1] - a[1]) };
    };
    const touchCapture = (e: PointerEvent): boolean => {
      if (e.pointerType !== "touch") return false;
      const p = this.local(e);
      if (e.type === "pointerdown") {
        touches.set(e.pointerId, p);
        if (touches.size === 2) {
          // drugi palec przerywa rozpoczęte przeciąganie lub rysowanie
          this.drag = null;
          this.snapMark = null;
          if (this.tool.id !== "select") this.tool.key(new KeyboardEvent("keydown", { key: "Escape" }));
          gesture = twoFingers();
          afterGesture = true;
          this.redraw();
        }
        return touches.size > 1;
      }
      if (e.type === "pointermove") {
        if (!touches.has(e.pointerId)) return afterGesture;
        touches.set(e.pointerId, p);
        if (gesture && touches.size >= 2) {
          const g = twoFingers();
          this.exec("view.pan", { dx: (g.mid[0] - gesture.mid[0]) / this.view.scale, dy: -(g.mid[1] - gesture.mid[1]) / this.view.scale });
          if (gesture.dist > 1 && g.dist > 1) {
            this.exec("view.zoom", { factor: g.dist / gesture.dist, at: this.view.toWorld(g.mid[0], g.mid[1]) });
          }
          gesture = g;
          this.redraw();
        }
        return afterGesture;
      }
      // pointerup / pointercancel: po geście pozostały palec nic nie robi, dopóki nie zostanie podniesiony
      touches.delete(e.pointerId);
      if (touches.size < 2) gesture = null;
      const swallow = afterGesture;
      if (touches.size === 0) afterGesture = false;
      return swallow;
    };
    for (const type of ["pointerdown", "pointermove", "pointerup", "pointercancel"]) {
      c.addEventListener(type, (e) => {
        if (touchCapture(e as PointerEvent)) e.stopImmediatePropagation();
      });
    }
    // pole tekstowe narzędzia zachowuje fokus przy klikaniu w litery
    c.addEventListener("mousedown", (e) => this.textTool.typing && e.preventDefault());
    c.addEventListener("pointerdown", (e) => {
      if (!this.textTool.typing) c.focus({ preventScroll: true });
      try {
        c.setPointerCapture(e.pointerId);
      } catch {
        // wskaźnik bez aktywnego kontaktu (np. syntetyczne zdarzenia) — przeciąganie działa i bez przechwycenia
      }
      const p = this.local(e);
      if (e.button === 2 && this.tool.context) {
        const items = this.tool.context(e);
        if (items) {
          this.showMenu(e.clientX, e.clientY, items);
          return;
        }
      }
      if (e.button === 1 || e.button === 2 || (e.button === 0 && e.altKey)) {
        this.drag = { kind: "pan", last: p };
        return;
      }
      if (e.button !== 0 || !this.scene) return;
      if (this.tool.id !== "select") {
        this.snapMark = this.snapLocal(p[0], p[1]);
        this.tool.down(this.snapMark, e);
        this.redraw();
        return;
      }
      const w = this.view.toWorld(p[0], p[1]);
      const hit = pick(this.scene, w[0], w[1], 4 / this.view.scale);
      if (hit) {
        const sel = this.scene.selection;
        if (e.shiftKey) {
          const ids = sel.includes(hit.id) ? sel.filter((i) => i !== hit.id) : [...sel, hit.id];
          this.run("selection.set", { ids });
          return;
        }
        const ids = sel.includes(hit.id) ? [...sel] : [hit.id];
        if (!sel.includes(hit.id)) {
          this.scene.selection = ids; // natychmiastowa odpowiedź; potwierdza doc.changed
          this.run("selection.set", { ids });
        }
        // chwycony punkt przyciąga się do cech obiektów (bez siatki — swobodne przesuwanie)
        const grab = this.snapLocal(p[0], p[1], { grid: false });
        const start: [number, number] = grab.kind === "none" ? w : [grab.x, grab.y];
        this.drag = { kind: "move", ids, start, offset: [0, 0], moved: false };
      } else {
        this.drag = { kind: "marquee", start: w, rect: [w[0], w[1], w[0], w[1]], add: e.shiftKey };
      }
      this.redraw();
    });
    c.addEventListener("pointermove", (e) => {
      const p = this.local(e);
      const w = this.view.toWorld(p[0], p[1]);
      this.cursor = w;
      const d = this.drag;
      if (d?.kind === "pan") {
        this.exec("view.pan", { dx: (p[0] - d.last[0]) / this.view.scale, dy: -(p[1] - d.last[1]) / this.view.scale });
        d.last = p;
      } else if (this.tool.id !== "select") {
        this.snapMark = this.snapLocal(p[0], p[1]);
        this.tool.move(this.snapMark, e, (e.buttons & 1) === 1);
      } else if (d?.kind === "move") {
        const raw = Math.hypot(w[0] - d.start[0], w[1] - d.start[1]) * this.view.scale;
        const t = this.snapLocal(p[0], p[1], { grid: false, exclude: new Set(d.ids) });
        this.snapMark = t;
        const target = t.kind === "none" ? w : [t.x, t.y];
        d.offset = [target[0] - d.start[0], target[1] - d.start[1]];
        if (raw > 2) d.moved = true;
      } else if (d?.kind === "marquee") {
        d.rect = [d.start[0], d.start[1], w[0], w[1]];
      }
      this.redraw();
    });
    const end = async (e: PointerEvent) => {
      const d = this.drag;
      this.drag = null;
      if (c.hasPointerCapture(e.pointerId)) c.releasePointerCapture(e.pointerId);
      if (this.tool.id !== "select" && d?.kind !== "pan" && e.button === 0) {
        const p = this.local(e);
        this.tool.up(this.snapLocal(p[0], p[1]), e);
        return this.redraw();
      }
      this.snapMark = null;
      if (!d || !this.scene) return this.redraw();
      if (d.kind === "move" && d.moved) {
        const [dx, dy] = d.offset;
        // podgląd przesunięcia zostaje do nadejścia nowej sceny
        this.drag = { ...d };
        await this.run("object.transform", { ids: d.ids, translate: [dx, dy] });
        await this.refresh();
        this.drag = null;
      } else if (d.kind === "marquee") {
        const r = d.rect;
        const small = Math.abs(r[2] - r[0]) * this.view.scale < 3 && Math.abs(r[3] - r[1]) * this.view.scale < 3;
        if (small) {
          if (!d.add && this.scene.selection.length) this.run("selection.clear");
        } else {
          const ids = inRect(this.scene, r);
          this.run("selection.set", { ids: d.add ? [...new Set([...this.scene.selection, ...ids])] : ids });
        }
      }
      this.redraw();
    };
    c.addEventListener("pointerup", end);
    c.addEventListener("pointercancel", end);
    c.addEventListener("dblclick", async (e) => {
      const at = this.pointer(e);
      // dwuklik zaraz po poprzedniej edycji: najpierw kończy się jej zapis
      const saved = this.textTool.saved;
      if (saved) await saved;
      const hit = this.tool.id === "select" || (saved && this.tool === this.textTool) ? this.textAt(at) : undefined;
      if (!hit) return this.tool.dblclick?.(e);
      const back = this.tool.id === "select";
      if (back) this.exec("tool.select", { tool: "text" });
      void this.textTool.begin(hit.id, at, back);
    });
    // klik poza menu zamyka je
    window.addEventListener("pointerdown", (e) => {
      if (this.menu && !this.menu.contains(e.target as Node)) this.hideMenu();
    }, true);
    c.addEventListener("pointerleave", () => {
      this.cursor = null;
      this.redraw();
    });
  }

  /** Skróty z rejestru dla poleceń bez wymaganych parametrów (edytor skrótów — M1.4b). */
  private bindKeys() {
    window.addEventListener("keydown", (e) => {
      if (this.modal) return;
      const target = e.target as HTMLElement;
      if (target && (target.tagName === "INPUT" || target.tagName === "TEXTAREA" || target.tagName === "SELECT")) return;
      if (this.menu && e.key === "Escape") {
        e.preventDefault();
        this.hideMenu();
        return;
      }
      // narzędzie ma pierwszeństwo (wpisywanie długości, Enter, Esc)
      if (this.tool.key(e)) {
        e.preventDefault();
        return;
      }
      if (e.key === "Escape" && this.tool.id !== "select") {
        e.preventDefault();
        this.exec("tool.select", { tool: "select" });
        return;
      }
      const combo = keyCombo(e);
      const nudge: Record<string, [number, number]> = {
        ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, 1], ArrowDown: [0, -1],
      };
      if (nudge[e.key] && this.scene?.selection.length) {
        e.preventDefault();
        const k = e.shiftKey ? 10 : 1;
        this.run("object.transform", { translate: [nudge[e.key][0] * k, nudge[e.key][1] * k] });
        return;
      }
      // skróty obowiązujące (domyślne z rejestru albo ustawione w edytorze skrótów)
      for (const [id, sc] of this.shortcuts) {
        const c = this.commands.get(id);
        if (!sc || !c) continue;
        if (normalizeShortcut(sc) === combo) {
          const file = ["file.open", "file.import", "file.save", "file.export", "gcode.export"].includes(id);
          if (!file && (c.params_schema.required?.length ?? 0) > 0) continue;
          e.preventDefault();
          if (file) {
            void this.fileAction(id);
            return;
          }
          if (id === "document.new") {
            void this.newDocument();
            return;
          }
          this.run(id);
          return;
        }
      }
    });
  }

  /** Definicje pasków (REQ-03-020…024, 029, 030); układ i dokowanie — `Toolbars`. */
  private toolbarDefs(): ToolbarDef[] {
    /** Przycisk z ikoną; `label` pokazuje też tekst (najczęstsze akcje plikowe). */
    const button = (id: string, key: string, ic: string, onclick: () => void, testid: string, label = false, shortcut = id) => {
      const sc = this.shortcuts.get(shortcut);
      const base = t(`${key}.title`) === `${key}.title` ? t(key) : t(`${key}.title`);
      const title = `${base}${sc ? ` (${sc})` : ""}`;
      return h("button", { title, class: label ? "" : "icon-only", "aria-label": title, "data-command": id, "data-testid": testid, onclick }, icon(ic), label ? t(key) : null);
    };
    const cmd = (id: string, key: string, ic: string, params: unknown = {}, testid = `tb-${id}`) => button(id, key, ic, () => void this.run(id, params), testid);
    // polecenie okna (widok, okna dialogowe) — wykonuje je to okno (REQ-01-029)
    const win = (id: string, key: string, ic: string, params: unknown, testid: string, label = false) => button(id, key, ic, () => this.exec(id, params), testid, label);
    const file = (id: string, key: string, ic: string, label = false) => button(id, key, ic, () => void this.fileAction(id), `tb-${id}`, label);
    const sep = () => h("span", { class: "sep" });
    const mainBar = (): HTMLElement[] => [
      h("span", { class: "brand" }, "BurnCraft"),
      button("doc.new", "tb-new", "new", () => void this.newDocument(), "tb-new", false, "document.new"),
      file("file.open", "tb-open", "open", true),
      file("file.import", "tb-import", "import", true),
      win("pcb.open", "tb-pcb", "pcb", {}, "tb-pcb"),
      file("file.save", "tb-save", "save", true),
      button("file.save", "tb-save-as", "save_as", () => void this.fileAction("file.save", true), "tb-file.save_as", false, ""),
      file("file.export", "tb-export", "export"),
      file("gcode.export", "tb-export-gcode", "gcode"),
      sep(),
      cmd("edit.undo", "tb-undo", "undo"),
      cmd("edit.redo", "tb-redo", "redo"),
      cmd("object.delete", "tb-delete", "delete"),
      sep(),
      win("view.zoom_page", "tb-zoom-page", "zoom_page", {}, "zoom-page"),
      win("view.zoom_selection", "tb-zoom-selection", "zoom_selection", {}, "zoom-selection"),
      win("view.actual_size", "tb-zoom-100", "zoom_100", {}, "zoom-100"),
      win("view.zoom", "tb-zoom-in", "zoom_in", { factor: 1.25 }, "zoom-in"),
      win("view.zoom", "tb-zoom-out", "zoom_out", { factor: 0.8 }, "zoom-out"),
      sep(),
      win("preview.open", "tb-preview", "preview", {}, "tb-preview", true),
      win("images.open", "tb-images", "images", {}, "tb-images"),
      win("trace.open", "tb-trace", "trace", {}, "tb-trace"),
      win("text.open", "tb-text", "text", {}, "text-btn"),
      win("font.open", "tb-fonts", "fonts", {}, "fonts-btn"),
      win("code.open", "tb-code", "code", {}, "code-btn"),
      win("data.open", "tb-data", "data", {}, "data-btn"),
      win("library.open", "tb-library", "library", {}, "library-btn"),
      win("camera.open", "tb-camera", "camera", {}, "camera-btn"),
      cmd("camera.overlay_update", "tb-overlay", "overlay"),
      win("pnc.open", "tb-pnc", "pnc", {}, "pnc-btn"),
      win("rotary.open", "tb-rotary", "rotary", {}, "rotary-btn"),
      win("stock.open", "tb-stock", "stock", {}, "stock-btn"),
      win("material.open", "tb-materials", "materials", {}, "tb-materials"),
      win("test.open", "tb-mattest", "mattest", {}, "tb-mattest"),
      sep(),
      win("dialog.open", "tb-settings", "settings", { dialog: "settings" }, "open-settings"),
      win("dialog.open", "tb-shortcuts", "shortcuts", { dialog: "shortcuts" }, "open-shortcuts"),
    ];
    const createBar = (): HTMLElement[] =>
      TOOLS.filter((tl) => !(this.beginner && ADVANCED_TOOLS.has(tl))).map((tl) =>
        h("button", {
          class: "tool", title: t(`tool-${tl}`), "aria-label": t(`tool-${tl}`), "data-testid": `tool-${tl}`,
          "aria-pressed": String(this.tool.id === tl), "data-command": "tool.select", onclick: () => this.exec("tool.select", { tool: tl }),
        }, icon(tl)),
      );
    const modesBar = (): HTMLElement[] => {
      const opt = (label: string, key: keyof ToolOptions, testid: string, parse: (v: number) => number | null) => {
        const input = h("input", { type: "text", inputmode: "decimal", class: "cell", value: String(this.toolOpts[key]), "data-testid": testid, "data-command": "tool.set_option", "aria-label": label, title: label });
        const commit = () => {
          const v = parse(Number(input.value.replace(",", ".")));
          if (v === null) {
            input.value = String(this.toolOpts[key]);
            return;
          }
          this.exec("tool.set_option", { key, value: v });
          input.value = String(this.toolOpts[key]);
        };
        input.addEventListener("keydown", (e: KeyboardEvent) => {
          e.stopPropagation();
          if (e.key === "Enter") commit();
        });
        input.addEventListener("change", commit);
        return h("label", { class: "opt", title: label }, label, input);
      };
      const count = (min: number) => (v: number) => (Number.isInteger(v) && v >= min && v <= 1000 ? v : null);
      const options: HTMLElement[] = this.tool.options?.() ?? [];
      if (this.tool.id === "polygon") options.push(opt(t("opt-sides"), "sides", "opt-sides", count(3)));
      if (this.tool.id === "star") {
        options.push(opt(t("opt-points"), "points", "opt-points", count(2)));
        options.push(opt(t("opt-ratio"), "ratio", "opt-ratio", (v) => (v > 0 && v < 1 ? v : null)));
      }
      const snaps = SNAP_LABELS.map((k) => {
        const label = t(`snaplbl-${k}`);
        const title = t("snap-toggle", { what: label.toLowerCase() });
        return h("label", { class: "opt", title },
          h("input", { type: "checkbox", checked: this.snapSettings[k], "data-testid": `snap-${k}`, "data-command": "snap.set", "aria-label": label, title,
            onchange: (e: Event) => this.exec("snap.set", { key: k, enabled: (e.target as HTMLInputElement).checked }) }),
          label);
      });
      return [...options, ...(options.length ? [sep()] : []), h("span", { class: "muted" }, t("snap-prefix")), ...snaps];
    };
    const numericBar = (): HTMLElement[] => {
      const tf = this.scene && transformFields(this, this.scene, this.transform, "num");
      return tf ? [tf.anchor, ...tf.fields, tf.lock] : disabledTransformFields("num");
    };
    const modifiersBar = (): HTMLElement[] => [
      ...(["union", "difference", "intersection", "xor", "cut"] as const).map((op) => cmd("path.boolean", `mod-${op}`, op, { op }, `mod-${op}`)),
      sep(),
      cmd("object.group", "tb-group", "group", {}, "mod-group"),
      cmd("object.ungroup", "tb-ungroup", "ungroup", {}, "mod-ungroup"),
      cmd("path.convert", "mod-convert", "convert", {}, "mod-convert"),
      cmd("path.break_apart", "mod-break", "break", {}, "mod-break"),
      cmd("path.close", "mod-close", "close", {}, "mod-close"),
      cmd("path.join", "mod-join", "join", {}, "mod-join"),
    ];
    const alignBar = (): HTMLElement[] => [
      ...(["left", "hcenter", "right", "top", "vcenter", "bottom"] as const).map((mode) =>
        cmd("object.align", `align-${mode}`, `align_${mode}`, { mode, to: "selection" }, `align-${mode}`)),
      sep(),
      cmd("object.distribute", "dist-h", "dist_h", { axis: "horizontal", by: "gaps" }, "dist-h"),
      cmd("object.distribute", "dist-v", "dist_v", { axis: "vertical", by: "gaps" }, "dist-v"),
      sep(),
      cmd("object.align_to_laser", "align-laser", "align_laser", {}, "align-laser"),
    ];
    const nodeBar = (): HTMLElement[] => {
      const acts = this.tool.id === "node" ? (this.tools.node as NodeTool).actions() : {};
      return ["delete", "smooth", "corner", "break", "join", "align-y", "align-x"].map((a) => {
        const f = (acts as Record<string, (() => void) | null>)[a] ?? null;
        const id = a.startsWith("align") ? "node.align" : `node.${a}`;
        return h("button", { title: t(`ctx-${a}`), "aria-label": t(`ctx-${a}`), "data-testid": `nodebar-${a}`, "data-command": id, class: "icon-only", disabled: !f, onclick: () => f?.() }, icon(`node_${a.replace("-", "_")}`));
      });
    };
    return [
      { id: "main", build: mainBar },
      { id: "create", build: createBar },
      { id: "modes", fixed: true, build: modesBar },
      { id: "numeric", build: numericBar },
      { id: "modifiers", advanced: true, build: modifiersBar },
      { id: "align", build: alignBar },
      { id: "node", advanced: true, build: nodeBar },
    ];
  }

  /** Przebudowa pasków (zmiana narzędzia, zaznaczenia, preferencji). */
  private buildToolbar() {
    if (!this.commands.size) return;
    this.toolbars ??= new Toolbars(this, this.toolbarDefs());
    this.toolbars.render();
  }

  private renderToolRow() {
    this.toolbars?.render();
  }

  private onTransformState() {
    if (this.scene) this.panels.update(this.scene);
    this.toolbars?.render();
  }

  private renderTabs(s: Scene) {
    const tabs = s.docs.map((d, i) =>
      h(
        "div",
        { class: `tab${i === s.active ? " active" : ""}`, "data-testid": `tab-${i}` },
        h("button", { class: "tab-name", title: d.path ?? d.name, onclick: () => i !== s.active && this.run("doc.switch", { index: i }) },
          `${d.name}${d.dirty ? " •" : ""}`),
        h("button", { class: "tab-close", title: t("tab-close"), "aria-label": t("tab-close"), onclick: async () => {
          const r = await this.rpc.execute("doc.close", { index: i }).catch((e: RpcError) => e);
          if (r instanceof RpcError && r.data?.code === "unsaved_changes" && (await confirmDialog(t("tab-discard", { name: d.name }), t("tab-discard-yes")))) {
            this.run("doc.close", { index: i, force: true });
          }
        } }, icon("x")),
      ),
    );
    $("tabs").replaceChildren(...tabs, h("button", { class: "tab-new", title: t("tab-new"), "aria-label": t("tab-new"), onclick: () => this.run("doc.new") }, "+"));
  }

  status() {
    const parts = [
      this.connected ? "" : t("status-disconnected"),
      this.cursor ? `X ${fmtLen(this.cursor[0])}  Y ${fmtLen(this.cursor[1])} ${getUnit()}` : "",
      `${Math.round(this.view.zoomPercent)}%`,
      this.scene ? t("status-selected", { n: this.scene.selection.length }) : "",
      this.snapMark && this.snapMark.kind !== "none" ? t("status-snap", { kind: t(`snap-${this.snapMark.kind}`) }) : "",
    ].filter(Boolean);
    const input = this.tool.input();
    const el = $("status");
    const pr = this.progress;
    const progress: HTMLElement[] = [];
    if (pr) {
      // jeden trwały element: przycisk Anuluj nie jest podmieniany w trakcie kliknięcia
      this.progressUi ??= {
        root: h("span", { class: "progress", "data-testid": "progress" }),
        bar: h("progress", { max: "1" }) as HTMLProgressElement,
        label: h("span", {}),
        cancel: h("button", { "data-testid": "progress-cancel", "data-command": "job.cancel", onclick: () => this.exec("job.cancel") }),
      };
      const u = this.progressUi;
      const title = this.commands.get(pr.command)?.title ?? pr.command;
      u.root.dataset.command = pr.command;
      u.bar.value = pr.fraction;
      u.bar.setAttribute("aria-label", title);
      u.label.textContent = t("status-progress", { command: title, percent: Math.round(pr.fraction * 100) });
      u.cancel.textContent = t("progress-cancel");
      u.cancel.title = t("progress-cancel");
      if (u.root.childElementCount === 0) u.root.append(u.bar, u.label, u.cancel);
      progress.push(u.root);
    }
    el.replaceChildren(
      h("span", { "data-testid": "status-text" }, parts.join("   ")),
      ...progress,
      ...(input === null ? [] : [h("span", { class: "tool-input", title: t("status-input-hint"), "data-testid": "tool-input" }, input)]),
      h("span", { class: "error", "data-testid": "status-error" }, this.message),
    );
    el.dataset.connected = String(this.connected);
  }
}

function createRenderer(canvas: HTMLCanvasElement): Renderer | null {
  try {
    return new Renderer(canvas);
  } catch (e) {
    console.error(e);
    return null;
  }
}

/** Liczba skończona z parametru polecenia; inaczej wyjątek. */
function finite(v: unknown): number {
  const n = Number(v);
  if (typeof v !== "number" || !Number.isFinite(n)) throw new Error("wartość musi być liczbą");
  return n;
}

/** Kolor #rrggbb z preferencji, inaczej domyślny. */
function validColor(v: unknown, def: string): string {
  return typeof v === "string" && /^#[0-9a-f]{6}$/i.test(v) ? v.toLowerCase() : def;
}

/** Kalibracja ekranu z preferencji: liczba z zakresu 0,25…4, inaczej 1. */
function validScale(v: unknown): number {
  const n = Number(v);
  return Number.isFinite(n) && n >= 0.25 && n <= 4 ? n : 1;
}

function normalizeShortcut(s: string): string {
  const parts = s.split("+").map((p) => p.trim());
  const key = parts.pop() ?? "";
  const mods = new Set(parts.map((p) => (p === "Cmd" || p === "Meta" ? "Ctrl" : p)));
  return [mods.has("Ctrl") ? "Ctrl" : "", mods.has("Shift") ? "Shift" : "", mods.has("Alt") ? "Alt" : "",
    key.length === 1 ? key.toUpperCase() : key === "Del" ? "Delete" : key === "Esc" ? "Escape" : key]
    .filter(Boolean)
    .join("+");
}

const app = new App();
(window as any).burncraft = app;
app.start();
