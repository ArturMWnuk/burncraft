// Okna maszyny (M2.5): Laser (REQ-03-033, 052–054), Przesuń (REQ-03-034…039),
// Konsola (REQ-03-040) i Makra (REQ-03-041). Każda kontrolka wywołuje polecenie
// rejestru (`data-command`, REQ-01-029); stan urządzenia odświeża `machine.status`.

import { h, num, parseNum } from "./dom";
import { t } from "./i18n";
import { icon } from "./icons";
import { Rpc } from "./rpc";
import { noPwm, Scene } from "./scene";

export interface MachineHost {
  rpc: Rpc;
  /** Polecenie z rejestru (log poleceń, błąd na pasku stanu). */
  run(id: string, params?: unknown): Promise<unknown>;
  /** Polecenie okna albo hosta (REQ-01-029). */
  exec(id: string, params?: unknown): unknown;
  setPref(key: string, value: unknown): Promise<void>;
  redraw(): void;
  /** Zmiana położenia głowicy (znacznik na kanwie). */
  onHead(): void;
  /** Okno dialogowe otwarte — skróty aplikacji wyłączone. */
  modal: boolean;
}

export interface JogSettings {
  step_xy: number;
  step_z: number;
  slow: number;
  fast: number;
  mode: "slow" | "fast";
}

export interface UsbGuide {
  ok: boolean;
  /** ok | winusb | udev | busy */
  kind: string;
  title: string;
  steps: string[];
}

export interface UsbFound {
  device: { vid: number; pid: number; product: string | null; driver: string | null; access: { state: string; driver?: string } };
  family: { id: string; name: string; driver: string; milestone: string } | null;
  guide: UsbGuide;
}

/** Sterowniki BurnCraft dostępne w tej wersji (rodziny USB z innym sterownikiem: „w etapie …”). */
const READY_DRIVERS = new Set<string>(["grbl", "lihuiyu", "moshi"]);

/** Profil urządzenia z `machine.list` (pola używane przez okno). */
interface Profile {
  name: string;
  driver: string;
  transport: { kind: string; [k: string]: unknown };
  workspace: [number, number];
  k40?: { board: string; board_id?: string | null; dpi?: number; scale?: [number, number] } | null;
  [k: string]: unknown;
}

/** Urządzenia fikcyjne (profile tylko do odczytu). */
const SIMULATORS = new Set(["Symulator", "Symulator K40 (Lihuiyu)", "Symulator Moshi"]);

const hex4 = (v: number) => v.toString(16).toUpperCase().padStart(4, "0");

/** Kroki przewodnika w języku interfejsu (tekst z rdzenia jest po polsku — dla CLI i MCP). */
function guideSteps(g: UsbGuide & { vid: number; pid: number }, driver: string | undefined): string[] {
  const ids = `${hex4(g.vid)} ${hex4(g.pid)}`;
  switch (g.kind) {
    case "winusb":
      return [
        ...(driver ? [t("usb-guide-vendor", { driver })] : []),
        t("usb-guide-winusb-1"),
        t("usb-guide-winusb-2", { ids }),
        t("usb-guide-winusb-3"),
        t("usb-guide-winusb-4"),
        ...(g.vid === 0x1a86 && g.pid === 0x5512 ? [t("usb-guide-ch341")] : []),
      ];
    case "udev":
      return [t("usb-guide-udev-1", { path: "/etc/udev/rules.d/99-burncraft.rules" }), t("usb-guide-udev-2"), t("usb-guide-udev-3")];
    case "busy":
      return [t("usb-guide-busy")];
    default:
      return g.steps;
  }
}

/** Kroki jogu XY do wyboru jednym kliknięciem (mm). */
const JOG_STEPS = [0.1, 1, 10, 50, 100];

/** Ostatnio połączone urządzenie — domyślny wybór na liście (wygoda, per przeglądarka). */
const DEVICE_KEY = "bc.device";

export const DEFAULT_JOG: JogSettings = { step_xy: 10, step_z: 1, slow: 5, fast: 50, mode: "fast" };

/** Domyślne kolory przycisków Start i Stop (REQ-03-052). */
export const START_COLOR = "#1f9d55";
export const STOP_COLOR = "#d63031";

const ORIGINS = ["top_left", "top", "top_right", "left", "center", "right", "bottom_left", "bottom", "bottom_right"];

interface Status {
  device: string;
  state: { state: string; wpos: number[]; mpos: number[]; alarm: [number, string] | null };
  job: { status: string };
  head: [number, number] | null;
}

interface JobStatus {
  status: string;
  percent: number;
  elapsed: string;
  pass?: number;
  passes?: number;
  layer?: number;
}

/** Fragment wiersza konsoli z klasą kolorowania. */
export interface Token {
  cls: string;
  text: string;
}

/** Kolorowanie składni wiersza konsoli (REQ-03-040): G-code wysłany i odpowiedzi GRBL. */
export function highlight(line: string, sent: boolean): Token[] {
  const out: Token[] = [];
  if (!sent) {
    const l = line.trim();
    const cls = /^ok$/i.test(l) ? "tok-ok" : /^error/i.test(l) ? "tok-error" : /^alarm/i.test(l) ? "tok-alarm" : /^\[.*\]$/.test(l) || /^</.test(l) ? "tok-msg" : /^\$/.test(l) ? "tok-dollar" : "tok-text";
    out.push({ cls, text: line });
    return out;
  }
  const re = /(;.*$|\(.*?\))|([GM]\d+(?:\.\d+)?)|([XYZIJKFSPRTABCHLN])(\s*[-+]?\d*\.?\d+)|(\$\S*)|(\s+)|(.)/giy;
  let m: RegExpExecArray | null;
  let plain = "";
  const flush = () => {
    if (plain) out.push({ cls: "tok-text", text: plain });
    plain = "";
  };
  while ((m = re.exec(line))) {
    if (m[1]) {
      flush();
      out.push({ cls: "tok-comment", text: m[1] });
    } else if (m[2]) {
      flush();
      out.push({ cls: /^m/i.test(m[2]) ? "tok-m" : "tok-g", text: m[2] });
    } else if (m[3]) {
      flush();
      out.push({ cls: "tok-axis", text: m[3] }, { cls: "tok-num", text: m[4].trim() });
    } else if (m[5]) {
      flush();
      out.push({ cls: "tok-dollar", text: m[5] });
    } else {
      plain += m[0];
    }
  }
  flush();
  return out;
}

function section(id: string, titleKey: string) {
  const body = h("div", { class: "panel-body" });
  const head = h("button", { class: "panel-head", "aria-expanded": "true", title: t("objects-toggle") }, t(titleKey));
  const root = h("section", { class: "panel machine", id: `panel-${id}`, "data-testid": `panel-${id}`, "data-tab": "machine" }, head, body);
  head.addEventListener("click", () => {
    const closed = root.classList.toggle("collapsed");
    head.setAttribute("aria-expanded", String(!closed));
  });
  return { root, body, head, titleKey };
}

export class Machine {
  /** Ostatni `machine.status` (null = brak urządzenia). */
  status: Status | null = null;
  job: JobStatus | null = null;
  jog: JogSettings = { ...DEFAULT_JOG };
  /** Parametry ostatniego jogu i startu (diagnostyka, testy). */
  lastJog: { axis: string; distance: number; speed: number } | null = null;
  lastStart: Record<string, unknown> | null = null;
  profiles: string[] = [];
  /** Pełne profile (płyta K40, transport) i warianty płyt Lihuiyu. */
  profileData: Profile[] = [];
  /** Niezapisane wpisy w polach płyty K40: odświeżenie okna ich nie kasuje. */
  private drafts = new Map<string, string>();
  private rendering = false;
  boards: { id: string; name: string; pwm: boolean }[] = [];
  /** Profil wybrany na liście przed połączeniem. */
  private picked: string | null = null;
  connected: string[] = [];
  positions: { name: string; x: number; y: number }[] = [];
  macros: { name: string; steps: unknown[] }[] = [];
  start = { from: "absolute", origin: "bottom_left" };
  private console: string[] = [];
  private consoleKey = "";
  history: string[] = [];
  private histPos = -1;
  private timer = 0;
  private polling = false;
  private selectionOnly = false;
  /** Kształt ramki i liczba obejść (REQ-10-011). */
  private frameKind = "rect";
  private frameRepeat = "1";

  private laser = section("laser", "panel-laser");
  private move = section("move", "panel-move");
  private cons = section("console", "panel-console");
  private mac = section("macros", "panel-macros");
  private consoleLog = h("div", { class: "console-log", "data-testid": "console-log", role: "log" });
  private consoleInput = h("input", { type: "text", class: "console-input", "data-testid": "console-input", "data-command": "device.raw", spellcheck: "false", autocomplete: "off" });
  private live: Record<string, HTMLElement> = {};
  /** Przyciski zależne od stanu urządzenia (testid → element z ostatniej przebudowy). */
  private gated = new Map<string, HTMLButtonElement>();
  private devSelect: HTMLSelectElement | null = null;
  /** Warstwy, które zostaną wypalone (zakładka Maszyna). */
  private jobLayers = h("div", { class: "job-layers", "data-testid": "job-layers" });
  private scene: Scene | null = null;
  /** Sekcja „Nowe urządzenie” rozwinięta; na początku tylko bez własnego profilu. */
  private setupOpen: boolean | null = null;
  // pola tekstowe trwałe: przebudowa okna po odświeżeniu listy nie kasuje wpisanego tekstu
  private posName = h("input", { type: "text", "data-testid": "pos-name", "data-command": "machine.position_save" });
  private macroName = h("input", { type: "text", "data-testid": "macro-name", "data-command": "macro.save" });
  private macroLines = h("textarea", { rows: 3, "data-testid": "macro-lines", "data-command": "macro.save" });
  private portInput = h("input", { type: "text", "data-testid": "laser-port", "data-command": "machine.profile_save" });
  /** Wynik kreatora „Znajdź mój laser” (REQ-13-192). */
  found: { port: { port: string; chip: string | null }; baud: number | null; variant: string | null; version: string | null; error: string | null; profile: unknown }[] | null = null;
  /** Urządzenia USB znanych rodzin laserów z kreatora (REQ-13-193). */
  usb: UsbFound[] = [];
  /** Przewodnik sterownika USB (REQ-13-020, REQ-13-021). */
  usbGuide: (UsbGuide & { vid: number; pid: number; name: string }) | null = null;

  constructor(root: HTMLElement, private bar: HTMLElement, private host: MachineHost) {
    root.append(this.laser.root, this.move.root, this.cons.root, this.mac.root);
    for (const el of [this.posName, this.macroName, this.macroLines, this.portInput]) el.addEventListener("keydown", (e) => e.stopPropagation());
    this.consoleInput.addEventListener("keydown", (e: KeyboardEvent) => {
      e.stopPropagation();
      if (e.key === "Enter") void this.send();
      else if (e.key === "ArrowUp" || e.key === "ArrowDown") {
        e.preventDefault();
        this.recall(e.key === "ArrowUp" ? 1 : -1);
      }
    });
    this.render();
  }

  get device(): string | null {
    return this.status?.device ?? null;
  }

  /** Położenie głowicy w układzie dokumentu (REQ-03-004). */
  get head(): [number, number] | null {
    return this.status?.head ?? null;
  }

  /** Preferencje: jog i historia konsoli (wywołuje okno po `prefs.get`). */
  applyPrefs(ui: Record<string, unknown>) {
    const j = ui.jog as Partial<JogSettings> | undefined;
    this.jog = { ...DEFAULT_JOG, ...(j && typeof j === "object" ? j : {}) };
    if (Array.isArray(ui.console_history)) this.history = ui.console_history.filter((x) => typeof x === "string").slice(-100);
    this.render();
  }

  /** Polecenie okna `jog.settings` (REQ-03-037/038). */
  setJog(p: Partial<JogSettings>) {
    const pos = (v: unknown, max: number) => typeof v === "number" && Number.isFinite(v) && v > 0 && v <= max;
    const next = { ...this.jog };
    if (p.step_xy !== undefined) {
      if (!pos(p.step_xy, 1000)) throw new Error("step_xy: 0–1000 mm");
      next.step_xy = p.step_xy;
    }
    if (p.step_z !== undefined) {
      if (!pos(p.step_z, 100)) throw new Error("step_z: 0–100 mm");
      next.step_z = p.step_z;
    }
    if (p.slow !== undefined) {
      if (!pos(p.slow, 1000)) throw new Error("slow: 0–1000 mm/s");
      next.slow = p.slow;
    }
    if (p.fast !== undefined) {
      if (!pos(p.fast, 1000)) throw new Error("fast: 0–1000 mm/s");
      next.fast = p.fast;
    }
    if (p.mode !== undefined) {
      if (p.mode !== "slow" && p.mode !== "fast") throw new Error("mode: slow | fast");
      next.mode = p.mode;
    }
    this.jog = next;
    void this.host.setPref("ui.jog", next);
    this.render();
    return {};
  }

  /** Odświeża listy (profile, pozycje, makra, ustawienia startu). */
  async reload() {
    try {
      const l = await this.host.rpc.execute<{ profiles: Profile[]; connected: string[]; selected: string | null; boards?: Machine["boards"] }>("machine.list", {});
      this.profiles = l.profiles.map((p) => p.name);
      this.profileData = l.profiles;
      this.boards = l.boards ?? [];
      this.connected = l.connected;
      this.positions = (await this.host.rpc.execute<{ positions: Machine["positions"] }>("machine.positions", {})).positions;
      this.macros = (await this.host.rpc.execute<{ macros: Machine["macros"] }>("macro.list", {})).macros;
      this.start = await this.host.rpc.execute("job.start_settings", {});
    } catch {
      // host bez urządzeń
    }
    await this.poll();
    this.ensurePolling();
    this.render();
  }

  private ensurePolling() {
    if (this.timer) return;
    this.timer = window.setInterval(() => void this.poll(), 200);
  }

  /** Stan urządzenia, zadania i konsoli (co 200 ms). */
  async poll() {
    if (this.polling) return;
    this.polling = true;
    const before = JSON.stringify(this.head);
    try {
      this.status = await this.host.rpc.execute<Status>("machine.status", {});
      this.job = await this.host.rpc.execute<JobStatus>("job.status", {});
      const c = await this.host.rpc.execute<{ lines: string[] }>("machine.console", {});
      this.console = c.lines;
    } catch {
      this.status = null;
      this.job = null;
    } finally {
      this.polling = false;
    }
    if (JSON.stringify(this.head) !== before) this.host.onHead();
    this.update();
  }

  // ---------- akcje ----------

  private async jogAxis(axis: "x" | "y" | "z", sign: number) {
    const step = axis === "z" ? this.jog.step_z : this.jog.step_xy;
    const speed = this.jog.mode === "slow" ? this.jog.slow : this.jog.fast;
    this.lastJog = { axis, distance: sign * step, speed };
    await this.host.run("device.jog", this.lastJog);
  }

  private async startJob() {
    this.lastStart = this.selectionOnly ? { selection_only: true } : {};
    await this.host.run("job.start", this.lastStart);
    await this.poll();
  }

  /** „Rozpocznij od tego miejsca” z okna Podgląd (REQ-09-013). */
  async startFrom(segment: number) {
    this.lastStart = { from_segment: segment, ...(this.selectionOnly ? { selection_only: true } : {}) };
    await this.host.run("job.start", this.lastStart);
    await this.poll();
  }

  private async send() {
    const line = this.consoleInput.value.trim();
    if (!line) return;
    this.history = [...this.history.filter((x) => x !== line), line].slice(-100);
    this.histPos = -1;
    this.consoleInput.value = "";
    void this.host.rpc.execute("prefs.set", { key: "ui.console_history", value: this.history }).catch(() => undefined);
    await this.host.run("device.raw", { line });
    await this.poll();
  }

  private recall(dir: number) {
    if (!this.history.length) return;
    const n = this.history.length;
    this.histPos = Math.max(-1, Math.min(n - 1, this.histPos + dir));
    this.consoleInput.value = this.histPos < 0 ? "" : this.history[n - 1 - this.histPos];
  }

  private async afterList() {
    await this.reload();
  }

  // ---------- widok ----------

  retranslate() {
    for (const s of [this.laser, this.move, this.cons, this.mac]) {
      s.head.textContent = t(s.titleKey);
      s.head.title = t("objects-toggle");
    }
    this.render();
  }

  /** Kolory Start/Stop z preferencji (REQ-03-052). */
  setColors(start: string, stop: string) {
    document.documentElement.style.setProperty("--start-color", start);
    document.documentElement.style.setProperty("--stop-color", stop);
  }

  private btn(testid: string, command: string, label: string, onclick: () => void, cls = "", ic = "") {
    const b = h("button", { class: cls, "data-testid": testid, "data-command": command, title: t(`${label}.title`) === `${label}.title` ? t(label) : t(`${label}.title`), "aria-label": t(label), onclick }, t(label));
    if (ic) b.prepend(icon(ic));
    return this.gate(testid, b);
  }

  /** Rejestruje przycisk, którego dostępność wynika ze stanu urządzenia (`update`). */
  private gate(testid: string, b: HTMLButtonElement): HTMLButtonElement {
    b.dataset.hint = b.title;
    this.gated.set(testid, b);
    return b;
  }

  private numInput(testid: string, label: string, value: number, apply: (v: number) => void) {
    const input = h("input", { type: "text", inputmode: "decimal", class: "cell", value: num(value), "data-testid": testid, "data-command": "jog.settings", title: t(label), "aria-label": t(label) });
    const commit = () => {
      const v = parseNum(input.value);
      if (v === null || v <= 0) {
        input.value = num(value);
        return;
      }
      apply(v);
    };
    input.addEventListener("keydown", (e: KeyboardEvent) => {
      e.stopPropagation();
      if (e.key === "Enter") commit();
    });
    input.addEventListener("change", commit);
    return h("label", { class: "field" }, h("span", {}, t(label)), input);
  }

  render() {
    // pola trwałe (Konsola, nazwy pozycji i makr, port) są przenoszone do nowych wierszy:
    // przeniesienie w DOM zabiera fokus — po przebudowie wraca razem z kursorem
    const keep = [this.consoleInput, this.posName, this.macroName, this.macroLines, this.portInput]
      .find((el) => el === document.activeElement);
    const caret = keep ? [keep.selectionStart, keep.selectionEnd] : null;
    const active = document.activeElement as HTMLInputElement | null;
    const draft = active?.dataset?.testid?.startsWith("k40-") && this.laser.body.contains(active) && active.type === "text" ? active : null;
    this.rendering = true;
    this.gated.clear();
    this.renderBar();
    this.renderLaser();
    this.renderMove();
    this.renderConsole();
    this.renderMacros();
    if (draft) {
      const next = this.laser.body.querySelector<HTMLInputElement>(`[data-testid="${draft.dataset.testid}"]`);
      const [a, b] = [draft.selectionStart, draft.selectionEnd];
      next?.focus({ preventScroll: true });
      if (next && a !== null && b !== null) next.setSelectionRange(a, b);
    }
    this.rendering = false;
    if (keep?.isConnected && document.activeElement !== keep) {
      keep.focus({ preventScroll: true });
      if (caret && caret[0] !== null && caret[1] !== null) keep.setSelectionRange(caret[0], caret[1]);
    }
    this.update();
  }

  /**
   * Pasek sterowania pod panelami: stan, postęp i przyciski zadania widoczne na
   * każdej zakładce — Stop nigdy nie wymaga przewijania (REQ-03-033).
   */
  private renderBar() {
    const live = (key: string, testid: string) => (this.live[key] = h("span", { "data-testid": testid, class: `live ${key}` }));
    const bar = (this.live.bar = h("progress", { max: "1", value: "0", "aria-label": t("laser-progress") }));
    this.live.jobRow = h("div", { class: "job-progress", hidden: true }, bar, live("progress", "laser-progress"), live("pass", "laser-pass"), live("time", "laser-time"));
    const only = () => (this.selectionOnly ? { selection_only: true } : {});
    this.bar.setAttribute("aria-label", t("panel-laser"));
    this.bar.replaceChildren(
      h("div", { class: "machine-state" }, h("span", { class: "dot", "aria-hidden": "true" }), live("state", "laser-state"), live("pos", "laser-pos")),
      this.live.jobRow,
      h("div", { class: "job-actions" },
        this.btn("laser-unlock", "device.unlock", "laser-unlock", () => void this.act("device.unlock"), "unlock", "unlock"),
        this.btn("laser-frame", "device.frame", "laser-frame", () => void this.host.run("device.frame", { ...only(), kind: this.frameKind, repeat: Number(this.frameRepeat) }), "", "frame"),
        this.btn("laser-start", "job.start", "laser-start", () => void this.startJob(), "start-btn", "start"),
        this.btn("laser-pause", "job.pause", "laser-pause", () => void this.act("job.pause"), "", "pause"),
        this.btn("laser-resume", "job.resume", "laser-resume", () => void this.act("job.resume"), "", "start"),
        this.btn("laser-stop", "job.stop", "laser-stop", () => void this.act("job.stop"), "stop-btn", "stop")),
    );
  }

  /** Polecenie zmieniające stan maszyny i natychmiastowe odświeżenie przycisków. */
  private async act(id: string, params: unknown = {}) {
    await this.host.run(id, params);
    await this.poll();
  }

  /** Domyślny wybór: podłączone, ostatnio używane, pierwsze prawdziwe urządzenie, symulator. */
  private preferred(): string | undefined {
    let last: string | null = null;
    try {
      last = localStorage.getItem(DEVICE_KEY);
    } catch {
      // bez pamięci przeglądarki
    }
    const known = (n: string | null | undefined): n is string => !!n && this.profiles.includes(n);
    if (known(this.picked)) return this.picked;
    if (this.device) return this.device;
    if (this.connected.length) return this.connected[0];
    if (known(last)) return last;
    return this.profiles.find((p) => !SIMULATORS.has(p)) ?? this.profiles[0];
  }

  private renderLaser() {
    const current = this.preferred();
    const dev = h("select", { "data-testid": "laser-device", "data-command": "machine.connect", title: t("laser-device"), "aria-label": t("laser-device"),
      // wybór profilu pokazuje jego ustawienia (płyta K40) przed połączeniem
      onchange: (e: Event) => {
        this.picked = (e.target as HTMLSelectElement).value;
        this.render();
      } },
      ...this.profiles.map((p) => h("option", { value: p, selected: p === current }, p)));
    this.devSelect = dev;
    const startFrom = h("select", { "data-testid": "laser-start-from", "data-command": "job.start_settings", title: t("laser-start-from"), "aria-label": t("laser-start-from"),
      onchange: async (e: Event) => {
        await this.host.run("job.start_settings", { from: (e.target as HTMLSelectElement).value });
        await this.afterList();
      } },
      ...["absolute", "current", "user_origin"].map((v) => h("option", { value: v, selected: v === this.start.from }, t(`start-from-${v}`))));
    const origins = h("div", { class: "job-origin", title: t("laser-job-origin"), role: "group", "aria-label": t("laser-job-origin") },
      ...ORIGINS.map((o) => h("button", { "data-testid": `laser-job-origin-${o}`, "data-command": "job.start_settings", "aria-pressed": String(o === this.start.origin),
        title: `${t("laser-job-origin")}: ${t(`origin-${o}`)}`, "aria-label": t(`origin-${o}`),
        onclick: async () => {
          await this.host.run("job.start_settings", { origin: o });
          await this.afterList();
        } })));
    const sel = h("input", { type: "checkbox", checked: this.selectionOnly, "data-testid": "laser-selection-only", "data-command": "job.start", title: t("laser-selection-only"), "aria-label": t("laser-selection-only"),
      onchange: (e: Event) => (this.selectionOnly = (e.target as HTMLInputElement).checked) });
    const choice = (id: string, command: string, value: string, options: string[], set: (v: string) => void) =>
      h("label", { class: "field col" }, h("span", {}, t(`laser-frame-${id}`)),
        h("select", { "data-testid": `laser-frame-${id}`, "data-command": command, title: t(`laser-frame-${id}.title`), onchange: (e: Event) => set((e.target as HTMLSelectElement).value) },
          ...options.map((v) => h("option", { value: v, selected: v === value }, t(`laser-frame-${id}-${v}`)))));
    this.laser.body.replaceChildren(
      h("div", { class: "row device-row" }, dev,
        this.btn("laser-connect", "machine.connect", "laser-connect", async () => {
          const name = dev.value;
          const ok = await this.host.run("machine.connect", { name });
          if (ok !== undefined) {
            try {
              localStorage.setItem(DEVICE_KEY, name);
            } catch {
              // tylko wygoda
            }
          }
          await this.afterList();
        }, "primary"),
        this.btn("laser-disconnect", "machine.disconnect", "laser-disconnect", async () => {
          await this.host.run("machine.disconnect", { device: dev.value });
          await this.afterList();
        })),
      ...this.k40Rows(dev.value),
      h("h4", {}, t("laser-job")),
      this.jobLayers,
      h("label", { class: "opt" }, sel, t("laser-selection-only")),
      h("div", { class: "row start-row" },
        choice("kind", "device.frame", this.frameKind, ["rect", "contour", "both"], (v) => (this.frameKind = v)),
        choice("repeat", "device.frame", this.frameRepeat, ["1", "3", "10", "1000"], (v) => (this.frameRepeat = v))),
      h("div", { class: "row" },
        this.btn("laser-preview", "preview.open", "laser-preview", () => this.host.exec("preview.open", this.selectionOnly ? { selection_only: true } : {}), "", "preview"),
        this.btn("laser-files", "files.open", "laser-files", () => this.host.exec("files.open"), "", "files")),
      h("h4", {}, t("laser-position")),
      h("div", { class: "row start-row" },
        h("label", { class: "field col" }, h("span", {}, t("laser-start-from")), startFrom),
        h("div", { class: "field col" }, h("span", {}, t("laser-job-origin")), origins)),
      h("div", { class: "row wrap" },
        this.btn("laser-home", "device.home", "laser-home", () => void this.act("device.home"), "", "home"),
        this.btn("laser-set-origin", "device.set_origin", "laser-set-origin", () => void this.act("device.set_origin"), "", "origin"),
        this.btn("laser-go-origin", "device.go_origin", "laser-go-origin", () => void this.act("device.go_origin"), "", "go_origin")),
      this.setupBox(),
    );
    this.renderJobLayers();
  }

  /** Scena dokumentu: lista warstw do wypalenia (wywołuje okno po odświeżeniu). */
  setScene(s: Scene) {
    const turned = JSON.stringify(this.scene?.rotary ?? null) !== JSON.stringify(s.rotary ?? null);
    this.scene = s;
    if (turned) {
      this.renderMove();
      this.update();
    }
    this.renderJobLayers();
  }

  /** Warstwy z włączonym wyjściem: tryb, prędkość, moc, przejścia; klik otwiera ustawienia (REQ-03-032). */
  private renderJobLayers() {
    const s = this.scene;
    if (!s) return;
    const used = new Set<number>();
    for (const o of s.objects) if (o.visible && !o.helper) for (const l of [o.layer, ...o.polyline_layers]) used.add(l);
    const dial = noPwm(s);
    const rows = s.layers.filter((l) => used.has(l.index) && l.output && l.role === "cut").map((l) =>
      h("button", { class: "job-layer", "data-testid": `job-layer-${l.index}`, "data-command": "layer.settings_open", title: t("layers-settings", { name: l.name }), "aria-label": t("layers-settings", { name: l.name }),
        onclick: () => this.host.exec("layer.settings_open", { index: l.index }) },
        h("span", { class: "swatch small", style: `background:${l.color}` }), h("b", {}, l.name), h("span", { class: "muted" }, t(`mode-${l.mode}`)),
        h("span", {}, `${num(l.speed)} mm/s`), h("span", {}, dial ? t("laser-power-dial") : `${num(l.power_max)}%`), h("span", {}, `×${l.passes}`), icon("tune")));
    this.jobLayers.replaceChildren(...(rows.length ? rows : [h("p", { class: "empty" }, t("laser-job-empty"))]));
  }

  /** Płyta K40 wybranego profilu: wariant, ID płyty, korekcja skali (REQ-13-046, 047). */
  private k40Rows(name: string): HTMLElement[] {
    const p = this.profileData.find((x) => x.name === name);
    if (!p || (p.driver !== "lihuiyu" && p.driver !== "moshi")) return [];
    const k = { board: "m2", dpi: 1000, scale: [1, 1] as [number, number], ...(p.k40 ?? {}) };
    const fixed = SIMULATORS.has(p.name);
    const save = async (patch: Partial<NonNullable<Profile["k40"]>>) => {
      // od najświeższego stanu: poprzedni zapis mógł się jeszcze nie odświeżyć w oknie
      const now = this.profileData.find((x) => x.name === name) ?? p;
      const k40 = { ...k, ...(now.k40 ?? {}), ...patch };
      if (k40.board_id === "") k40.board_id = null;
      const profile = { ...now, k40 };
      this.profileData = this.profileData.map((x) => (x.name === name ? profile : x));
      await this.host.run("machine.profile_save", { profile });
      await this.afterList();
    };
    // wpis zostaje w `drafts` do zatwierdzenia (Enter albo wyjście z pola)
    const edit = (testid: string, value: string, apply: (v: string) => void) => {
      const key = `${name}|${testid}`;
      const commit = () => {
        const v = this.drafts.get(key);
        if (v === undefined || this.rendering) return;
        this.drafts.delete(key);
        apply(v);
      };
      return {
        "data-testid": testid,
        value: this.drafts.get(key) ?? value,
        oninput: (e: Event) => void this.drafts.set(key, (e.target as HTMLInputElement).value),
        onchange: commit,
        onblur: commit,
      };
    };
    const stop = (e: Event) => e.stopPropagation();
    const board = h("select", { "data-testid": "k40-board", "data-command": "machine.profile_save", title: t("k40-board"), "aria-label": t("k40-board"), disabled: fixed || p.driver === "moshi",
      onchange: (e: Event) => void save({ board: (e.target as HTMLSelectElement).value }) },
      ...this.boards.map((b) => h("option", { value: b.id, selected: b.id === k.board }, `${b.name}${b.pwm ? "" : ` — ${t("k40-no-pwm")}`}`)));
    const id = h("input", { type: "text", ...edit("k40-board-id", k.board_id ?? "", (v) => void save({ board_id: v.trim() })), "data-command": "machine.profile_save", title: t("k40-board-id"), "aria-label": t("k40-board-id"),
      disabled: fixed || p.driver === "moshi", placeholder: t("k40-board-id-hint"), onkeydown: stop });
    const scale = (i: 0 | 1) => h("input", { type: "text", inputmode: "decimal", class: "cell", "data-command": "machine.profile_save",
      title: t(i ? "k40-scale-y" : "k40-scale-x"), "aria-label": t(i ? "k40-scale-y" : "k40-scale-x"), disabled: fixed, onkeydown: stop,
      ...edit(`k40-scale-${i ? "y" : "x"}`, num(k.scale[i]), (raw) => {
        const v = parseNum(raw);
        if (v === null) return this.render();
        const s = this.profileData.find((x) => x.name === name)?.k40?.scale ?? k.scale;
        void save({ scale: i ? [s[0], v] : [v, s[1]] });
      }) });
    return [
      h("h4", {}, t(p.driver === "moshi" ? "k40-title-moshi" : "k40-title")),
      h("label", { class: "field wide" }, h("span", {}, t("k40-board")), board),
      h("label", { class: "field wide" }, h("span", {}, t("k40-board-id")), id),
      h("div", { class: "row" }, h("span", { class: "muted" }, t("k40-scale")), scale(0), scale(1), h("span", { class: "muted" }, `${num(k.dpi ?? 1000)} dpi`)),
      ...(fixed ? [h("p", { class: "muted", "data-testid": "k40-fixed" }, t("k40-fixed"))] : []),
    ];
  }

  /** „Nowe urządzenie” zwinięte, gdy użytkownik ma już własny profil. */
  private setupBox(): HTMLElement {
    if (this.setupOpen === null && this.profiles.length) this.setupOpen = this.profiles.every((p) => SIMULATORS.has(p));
    const box = h("details", { class: "setup", "data-testid": "laser-setup", open: this.setupOpen ?? false }, h("summary", {}, t("laser-setup")), ...this.setupRows());
    box.addEventListener("toggle", () => (this.setupOpen = box.open));
    return box;
  }

  /** Nowe urządzenie: kreator „Znajdź mój laser” i profil portu szeregowego. */
  private setupRows(): HTMLElement[] {
    const serial = (port: string, baud: number) => ({ name: `Laser ${port}`, driver: "grbl", transport: { kind: "serial", port, baud } });
    const add = async (profile: unknown) => {
      await this.host.run("machine.profile_save", { profile });
      await this.afterList();
    };
    this.portInput.placeholder = t("laser-port");
    this.portInput.title = t("laser-port");
    this.portInput.setAttribute("aria-label", t("laser-port"));
    const found = (this.found ?? []).map((f, i) =>
      h("div", { class: "row" },
        h("span", { class: "muted" }, `${f.port.port}${f.port.chip ? ` (${f.port.chip})` : ""}: ${f.variant ? `${f.variant} ${f.version ?? ""} @ ${f.baud}` : f.error ?? t("laser-found-none")}`),
        h("button", { "data-testid": `laser-found-${i}`, "data-command": "machine.profile_save", title: t("laser-found-add"), "aria-label": t("laser-found-add"),
          onclick: () => void add(f.profile ?? serial(f.port.port, f.baud ?? 115200)) }, t("laser-found-add"))));
    return [
      h("div", { class: "row wrap" },
        this.btn("laser-find", "machine.find", "laser-find", async () => {
          const r = (await this.host.run("machine.find", {})) as { found: Machine["found"]; usb?: UsbFound[] } | undefined;
          this.found = r?.found ?? [];
          this.usb = r?.usb ?? [];
          this.hideGuide();
          this.render();
        }),
        this.portInput,
        this.btn("laser-add-port", "machine.profile_save", "laser-add-port", () => {
          const p = this.portInput.value.trim();
          if (p) void add(serial(p, 115200));
        })),
      ...(this.found && !this.found.length && !this.usb.length ? [h("p", { class: "empty", "data-testid": "laser-found-empty" }, t("laser-found-empty"))] : found),
      ...this.usbRows(),
    ];
  }

  /** Urządzenia USB z kreatora i przewodnik sterownika (REQ-13-193, REQ-13-020/021). */
  private usbRows(): HTMLElement[] {
    if (!this.usb.length) return [];
    const rows = this.usb.map((u, i) => {
      const name = u.family?.name ?? u.device.product ?? "USB";
      const state = u.device.access.state;
      return h("div", { class: "row usb-dev", "data-testid": `laser-usb-${i}`, "data-state": state },
        h("span", {}, `${name} (${hex4(u.device.vid)}:${hex4(u.device.pid)})`),
        h("span", { class: `badge usb-${state}` }, t(`usb-state-${state}`)),
        !u.family || !READY_DRIVERS.has(u.family.driver) ? h("span", { class: "muted" }, u.family?.milestone ? t("usb-driver-soon", { milestone: u.family.milestone }) : t("usb-unsupported")) : null,
        ...(u.family?.driver === "lihuiyu" ? this.k40AddButtons(u, i) : []),
        u.guide.ok ? null : h("button", { "data-testid": `laser-usb-${i}-guide`, "data-command": "machine.usb_guide", title: t("usb-guide-open"), "aria-label": t("usb-guide-open"),
          onclick: async () => {
            const g = (await this.host.run("machine.usb_guide", { vid: u.device.vid, pid: u.device.pid })) as UsbGuide | undefined;
            if (g) this.showGuide({ ...g, vid: u.device.vid, pid: u.device.pid, name }, u.device.access.driver);
          } }, t("usb-guide-open")));
    });
    return [h("h4", {}, t("laser-usb")), ...rows];
  }

  /** Profil K40 z urządzenia USB CH341: WinUSB natywnie albo sterownik producenta CH341DLL (REQ-13-039, 040). */
  private k40AddButtons(u: UsbFound, i: number): HTMLElement[] {
    const vendor = u.device.access.state === "vendor_driver";
    const transport = vendor ? { kind: "ch341_dll", index: 0 } : { kind: "usb", vid: u.device.vid, pid: u.device.pid };
    const add = (driver: "lihuiyu" | "moshi") => async () => {
      const name = driver === "moshi" ? "Moshi (USB)" : "K40 (USB)";
      const workspace = driver === "moshi" ? [330, 210] : [310, 210];
      await this.host.run("machine.profile_save", { profile: { name, driver, transport, workspace, k40: { board: "m2" } } });
      await this.afterList();
    };
    return [
      h("button", { "data-testid": `laser-usb-${i}-add-k40`, "data-command": "machine.profile_save", title: t("usb-add-k40"), "aria-label": t("usb-add-k40"), onclick: () => void add("lihuiyu")() }, t("usb-add-k40")),
      h("button", { "data-testid": `laser-usb-${i}-add-moshi`, "data-command": "machine.profile_save", title: t("usb-add-moshi"), "aria-label": t("usb-add-moshi"), onclick: () => void add("moshi")() }, t("usb-add-moshi")),
    ];
  }

  private guideRoot: HTMLElement | null = null;

  /** Przewodnik sterownika w oknie dialogowym (panel boczny jest za wąski na kroki). */
  private showGuide(g: UsbGuide & { vid: number; pid: number; name: string }, driver: string | undefined) {
    this.hideGuide();
    this.usbGuide = g;
    this.host.modal = true;
    const close = () => this.hideGuide();
    const box = h("div", { class: "dialog usb-guide", role: "dialog", "aria-label": t(`usb-guide-title-${g.kind}`) },
      h("h2", {}, t(`usb-guide-title-${g.kind}`)),
      h("p", { class: "muted" }, `${g.name} (USB ID ${hex4(g.vid)}:${hex4(g.pid)})`),
      h("ol", {}, ...guideSteps(g, driver).map((s) => h("li", {}, s))),
      h("div", { class: "row" },
        h("button", { "data-testid": "laser-usb-guide-close", "data-command": "machine.usb_guide", title: t("usb-guide-close"), onclick: close }, t("usb-guide-close"))));
    this.guideRoot = h("div", { class: "dialog-backdrop", "data-testid": "laser-usb-guide" }, box);
    this.guideRoot.addEventListener("keydown", (e: KeyboardEvent) => {
      e.stopPropagation();
      if (e.key === "Escape") close();
    });
    document.body.append(this.guideRoot);
    box.querySelector("button")?.focus();
  }

  private hideGuide() {
    if (!this.guideRoot) return;
    this.guideRoot.remove();
    this.guideRoot = null;
    this.usbGuide = null;
    this.host.modal = false;
  }

  private renderMove() {
    const jb = (testid: string, axis: "x" | "y" | "z", sign: number, label: string, ic: string) =>
      this.gate(testid, h("button", { class: "jog", "data-testid": testid, "data-command": "device.jog", title: t(`jog-${axis}`, { dir: label }), "aria-label": t(`jog-${axis}`, { dir: label }),
        onclick: () => void this.jogAxis(axis, sign) }, icon(ic), `${axis.toUpperCase()}${label}`));
    const mode = (m: "slow" | "fast") =>
      h("button", { "data-testid": `jog-mode-${m}`, "data-command": "jog.settings", "aria-pressed": String(this.jog.mode === m), title: t(`jog-mode-${m}`), "aria-label": t(`jog-mode-${m}`),
        onclick: () => this.host.exec("jog.settings", { mode: m }) }, t(`jog-mode-${m}`));
    const name = this.posName;
    name.placeholder = t("pos-name");
    name.title = t("pos-name");
    name.setAttribute("aria-label", t("pos-name"));
    const list = this.positions.map((p, i) =>
      h("div", { class: "row" },
        this.gate(`pos-go-${i}`, h("button", { class: "pos", "data-testid": `pos-go-${i}`, "data-command": "device.position_go", title: t("pos-go"), "aria-label": `${t("pos-go")}: ${p.name}`,
          onclick: () => void this.host.run("device.position_go", { name: p.name }) }, `${p.name} (${num(p.x)}, ${num(p.y)})`)),
        h("button", { class: "icon", "data-testid": `pos-del-${i}`, "data-command": "machine.position_delete", title: t("pos-delete"), "aria-label": t("pos-delete"),
          onclick: async () => {
            await this.host.run("machine.position_delete", { name: p.name });
            await this.afterList();
          } }, icon("x"))));
    const rot = this.scene?.rotary;
    // obrotnica: kąt przedmiotu; podajnik z silnikiem: droga materiału (REQ-03-036)
    const turns = rot?.kind === "feeder" ? [-100, -10, 10, 100] : [-90, -10, 10, 90];
    const turn = (v: number) => {
      const unit = rot?.kind === "feeder" ? " mm" : "°";
      const label = `${v > 0 ? "+" : "−"}${Math.abs(v)}${unit}`;
      return this.gate(`jog-r-${v}`, h("button", { "data-testid": `jog-r-${v}`, "data-command": "rotary.jog", title: t(`jog-${rot?.kind ?? "rotary"}.title`, { move: label }),
        onclick: () => void this.host.run("rotary.jog", rot?.kind === "feeder" ? { distance: v } : { degrees: v }) }, label));
    };
    this.move.body.replaceChildren(
      h("div", { class: "jog-grid" },
        h("span", {}), jb("jog-y-plus", "y", 1, "+", "up"), h("span", {}), jb("jog-z-plus", "z", 1, "+", "up"),
        jb("jog-x-minus", "x", -1, "−", "left"), h("span", { class: "muted" }, `${num(this.jog.step_xy)} mm`), jb("jog-x-plus", "x", 1, "+", "right"), h("span", { class: "muted" }, `${num(this.jog.step_z)} mm`),
        h("span", {}), jb("jog-y-minus", "y", -1, "−", "down"), h("span", {}), jb("jog-z-minus", "z", -1, "−", "down")),
      h("div", { class: "seg steps", role: "group", "aria-label": t("jog-step-xy") },
        ...JOG_STEPS.map((v) => h("button", { "data-testid": `jog-step-${v}`, "data-command": "jog.settings", "aria-pressed": String(this.jog.step_xy === v), title: `${t("jog-step-xy")}: ${num(v)}`,
          onclick: () => this.host.exec("jog.settings", { step_xy: v }) }, num(v)))),
      h("div", { class: "row wrap" },
        this.numInput("jog-step-xy", "jog-step-xy", this.jog.step_xy, (v) => this.host.exec("jog.settings", { step_xy: v })),
        this.numInput("jog-step-z", "jog-step-z", this.jog.step_z, (v) => this.host.exec("jog.settings", { step_z: v }))),
      h("div", { class: "row wrap" },
        this.numInput("jog-slow", "jog-slow", this.jog.slow, (v) => this.host.exec("jog.settings", { slow: v })),
        this.numInput("jog-fast", "jog-fast", this.jog.fast, (v) => this.host.exec("jog.settings", { fast: v })),
        h("div", { class: "seg", role: "group", "aria-label": t("jog-speed") }, mode("slow"), mode("fast"))),
      ...(rot?.jog ? [h("h4", {}, t(`jog-${rot.kind}`)), h("div", { class: "row wrap", "data-testid": "jog-rotary" }, ...turns.map(turn))] : []),
      h("h4", {}, t("pos-title")),
      h("div", { class: "row" }, name,
        this.btn("pos-save", "machine.position_save", "pos-save", async () => {
          if (!name.value.trim()) return;
          await this.host.run("machine.position_save", { name: name.value.trim() });
          name.value = "";
          await this.afterList();
        })),
      ...list,
    );
  }

  private renderConsole() {
    this.consoleInput.placeholder = t("console-placeholder");
    this.consoleInput.title = t("console-input");
    this.consoleInput.setAttribute("aria-label", t("console-input"));
    this.consoleKey = "";
    this.cons.body.replaceChildren(
      this.consoleLog,
      h("div", { class: "row" }, this.consoleInput, this.btn("console-send", "device.raw", "console-send", () => void this.send())),
    );
  }

  private renderMacros() {
    const name = this.macroName;
    const lines = this.macroLines;
    name.placeholder = t("macro-name");
    name.title = t("macro-name");
    name.setAttribute("aria-label", t("macro-name"));
    lines.placeholder = t("macro-lines-hint");
    lines.title = t("macro-lines-hint");
    lines.setAttribute("aria-label", t("macro-lines"));
    const list = this.macros.map((m, i) =>
      h("div", { class: "row" },
        this.gate(`macro-run-${i}`, h("button", { class: "macro", "data-testid": `macro-run-${i}`, "data-command": "macro.run", title: t("macro-run"), "aria-label": `${t("macro-run")}: ${m.name}`,
          onclick: async () => {
            await this.host.run("macro.run", { name: m.name });
            await this.poll();
          } }, icon("start"), m.name)),
        h("button", { class: "icon", "data-testid": `macro-del-${i}`, "data-command": "macro.delete", title: t("macro-delete"), "aria-label": t("macro-delete"),
          onclick: async () => {
            await this.host.run("macro.delete", { name: m.name });
            await this.afterList();
          } }, icon("x"))));
    this.mac.body.replaceChildren(
      ...(list.length ? list : [h("p", { class: "empty" }, t("macro-empty"))]),
      h("h4", {}, t("macro-new")),
      name,
      lines,
      this.btn("macro-save", "macro.save", "macro-save", async () => {
        const steps = parseMacro(lines.value);
        if (!name.value.trim() || !steps.length) return;
        const ok = await this.host.run("macro.save", { macro: { name: name.value.trim(), steps } });
        if (ok !== undefined) {
          name.value = "";
          lines.value = "";
        }
        await this.afterList();
      }),
    );
  }

  /** Dostępność przycisków według stanu urządzenia i zadania; powód w podpowiedzi. */
  private applyGates(state: string, job: string) {
    const online = !!this.status;
    const busy = job === "running" || job === "paused";
    const alarm = state === "alarm";
    for (const [id, b] of this.gated) {
      let why = "";
      if (MOTION.test(id)) {
        if (!online) why = "gate-offline";
        else if (busy) why = "gate-busy";
        // bazowanie jest właśnie sposobem wyjścia z alarmu
        else if (alarm && id !== "laser-home") why = "gate-alarm";
      } else if (ONLINE.test(id) && !online) why = "gate-offline";
      else if (id === "laser-pause" && job !== "running") why = "gate-idle";
      b.disabled = !!why;
      const hint = b.dataset.hint ?? "";
      b.title = why ? `${hint} — ${t(why)}` : hint;
      if (id === "laser-pause") b.hidden = job === "paused";
      else if (id === "laser-resume") b.hidden = job !== "paused";
      else if (id === "laser-unlock") b.hidden = !alarm;
      else if (id === "laser-connect") b.hidden = online && this.devSelect?.value === this.device;
      else if (id === "laser-disconnect") b.hidden = !(online && this.devSelect?.value === this.device);
    }
  }

  /** Aktualizacja stanu bez przebudowy kontrolek (co 200 ms). */
  private update() {
    const st = this.status;
    const job = this.job;
    const l = this.live;
    if (!l.state) return;
    const state = st?.state.state ?? "disconnected";
    l.state.dataset.state = state;
    this.bar.dataset.state = state;
    l.state.dataset.job = job?.status ?? "none";
    const js = job?.status ?? "none";
    l.state.textContent = st
      ? `${st.device}: ${t(`state-${state}`)}${st.state.alarm ? ` — ${st.state.alarm[1]}` : ""}${js !== "none" ? ` · ${t(`job-${js}`)}` : ""}`
      : t("laser-offline");
    l.state.title = l.state.textContent ?? "";
    l.pos.textContent = st ? `X ${num(st.state.wpos[0])}  Y ${num(st.state.wpos[1])}  Z ${num(st.state.wpos[2] ?? 0)}` : "";
    const active = job && job.status !== "none";
    l.jobRow.hidden = !active;
    (l.bar as HTMLProgressElement).value = active ? job.percent / 100 : 0;
    this.applyGates(state, js);
    l.progress.textContent = active ? `${Math.floor(job.percent)}%` : "";
    l.pass.textContent = active && job.pass ? t("laser-pass", { pass: job.pass, passes: job.passes ?? job.pass }) : "";
    // czas widoczny także po zakończeniu zadania (REQ-03-053)
    l.time.textContent = active ? `${t(job.status === "done" ? "laser-time-done" : "laser-time")} ${job.elapsed}` : "";
    l.time.dataset.status = job?.status ?? "none";
    // konsola: tylko nowe wiersze
    const lines = this.console.filter((x) => !/^<\s*</.test(x)).slice(-300);
    const key = `${lines.length}:${lines[lines.length - 1] ?? ""}`;
    if (key !== this.consoleKey) {
      this.consoleKey = key;
      const atEnd = this.consoleLog.scrollTop + this.consoleLog.clientHeight >= this.consoleLog.scrollHeight - 4;
      this.consoleLog.replaceChildren(...lines.map((x) => {
        const sent = x.startsWith(">");
        const body = x.replace(/^[<>]\s?/, "");
        return h("div", { class: sent ? "line-sent" : "line-recv" }, h("span", { class: "dir" }, sent ? "›" : "‹"),
          ...highlight(body, sent).map((tk) => h("span", { class: tk.cls }, tk.text)));
      }));
      if (atEnd) this.consoleLog.scrollTop = this.consoleLog.scrollHeight;
    }
  }
}

/** Ruch głowicy: niedostępny bez połączenia, w trakcie zadania i w alarmie. */
const MOTION = /^(laser-(start|frame|home|set-origin|go-origin)|jog-[xyzr]-|pos-go-)/;
/** Wymaga tylko połączenia. */
const ONLINE = /^(pos-save|macro-run-|console-send)/;

/** Wiersze makra: surowe polecenia sterownika albo `@id {json}` — polecenie rejestru. */
export function parseMacro(text: string): unknown[] {
  return text.split(/\r?\n/).map((l) => l.trim()).filter(Boolean).map((l) => {
    const m = /^@([\w.]+)\s*(\{.*\})?$/.exec(l);
    if (m) return { kind: "command", id: m[1], params: m[2] ? JSON.parse(m[2]) : {} };
    return { kind: "raw", line: l };
  });
}
