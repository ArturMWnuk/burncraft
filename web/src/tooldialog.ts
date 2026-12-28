// Wspólna podstawa okien narzędziowych (Biblioteka materiałów, Test materiałowy):
// otwieranie i zamykanie poleceniem okna, Escape, zachowanie fokusu przy przerysowaniu
// i pola z `data-command` (REQ-01-029). Teksty pól: `<prefiks>-<nazwa>` i `.title`.

import { h, parseNum } from "./dom";
import { t } from "./i18n";
import { Rpc, RpcError } from "./rpc";
import { Scene } from "./scene";

export interface ToolDialogHost {
  rpc: Rpc;
  modal: boolean;
  scene: Scene | null;
  /** Aktywna warstwa. */
  layer: number;
  /** Id wykonanych poleceń (diagnostyka, testy REQ-01-029). */
  commandLog: string[];
  exec(id: string, params?: unknown): unknown;
  refresh(): Promise<void>;
}

export type Option = string | { value: string; label: string };

export abstract class ToolDialog {
  protected root: HTMLElement | null = null;
  protected box: HTMLElement | null = null;
  protected busy = false;
  protected error = "";
  /** Kod błędu z hosta (np. `exists`), gdy polecenie się nie udało. */
  protected errorCode = "";
  /** Wciśnięty przycisk myszy w oknie: przerysowanie czeka, bo podmiana kontrolki połyka kliknięcie. */
  private pressed = false;
  private waiting = false;

  /** `prefix` kluczy tekstów i data-testid, `cls` klasa okna, `closeId` polecenie zamknięcia. */
  constructor(protected host: ToolDialogHost, private prefix: string, private cls: string, protected closeId: string) {}

  protected abstract view(): (Node | string)[];

  protected show() {
    this.host.modal = true;
    this.error = "";
    if (!this.root) {
      this.box = h("div", { class: `dialog ${this.cls}`, role: "dialog", "aria-modal": "true", tabindex: -1 });
      this.root = h("div", { class: "dialog-backdrop", "data-testid": `${this.prefix}-dialog` }, this.box);
      this.root.addEventListener("keydown", (e: KeyboardEvent) => {
        e.stopPropagation();
        if (e.key === "Escape") this.host.exec(this.closeId);
      });
      // lista rozwijana przejmuje mysz i nie zgłasza puszczenia przycisku
      this.root.addEventListener("pointerdown", (e) => (this.pressed = !(e.target as HTMLElement).closest("select")));
      for (const ev of ["pointerup", "pointercancel", "blur"]) window.addEventListener(ev, this.release, true);
      document.body.append(this.root);
    }
    this.render();
    this.box?.focus({ preventScroll: true });
  }

  close() {
    if (!this.root) return {};
    for (const ev of ["pointerup", "pointercancel", "blur"]) window.removeEventListener(ev, this.release, true);
    this.pressed = this.waiting = false;
    this.root.remove();
    this.root = this.box = null;
    this.host.modal = false;
    return {};
  }

  retranslate() {
    if (this.root) this.render();
  }

  /** Zaległe przerysowanie rusza po obsłużeniu kliknięcia. */
  private release = (e: Event) => {
    // `blur` pól wewnątrz okna też tu dochodzi; liczy się tylko utrata fokusu przez okno programu
    if (!this.pressed || (e.type === "blur" && e.target !== window)) return;
    setTimeout(() => {
      this.pressed = false;
      if (!this.waiting) return;
      this.waiting = false;
      this.render();
    });
  };

  protected render() {
    if (!this.box) return;
    if (this.pressed) {
      this.waiting = true;
      return;
    }
    // przerysowanie nie zabiera fokusu, zaznaczenia w polu ani przewinięcia
    const active = this.box.contains(document.activeElement) ? (document.activeElement as HTMLElement).dataset.testid : undefined;
    const typing = active ? (document.activeElement as HTMLInputElement) : null;
    const range = typing && (typing.type === "text" || typing.type === "textarea") ? ([typing.selectionStart, typing.selectionEnd] as const) : null;
    const scroll = [...this.box.querySelectorAll<HTMLElement>("[data-scroll]")].map((e) => [e.dataset.scroll!, e.scrollTop] as const);
    const top = this.box.scrollTop;
    this.box.setAttribute("aria-label", t(`${this.prefix}-title`));
    this.box.replaceChildren(h("h2", {}, t(`${this.prefix}-title`)), ...this.view());
    for (const [k, v] of scroll) {
      const e = this.box.querySelector<HTMLElement>(`[data-scroll="${k}"]`);
      if (e) e.scrollTop = v;
    }
    this.box.scrollTop = top;
    if (!active) return;
    const el = this.box.querySelector<HTMLElement>(`[data-testid="${active}"]`);
    el?.focus({ preventScroll: true });
    if (range && el && "setSelectionRange" in el) (el as HTMLInputElement).setSelectionRange(...range);
    if (!this.box.contains(document.activeElement)) this.box.focus({ preventScroll: true });
  }

  /** Polecenie hosta; błąd trafia do okna i zwraca `undefined`. */
  protected async call<T>(id: string, params: unknown = {}, change = true): Promise<T | undefined> {
    if (this.busy) return undefined;
    this.busy = true;
    this.error = this.errorCode = "";
    if (change) this.render();
    try {
      this.host.commandLog.push(id);
      return await this.host.rpc.execute<T>(id, params);
    } catch (e) {
      this.error = String((e as Error).message ?? e);
      this.errorCode = (e instanceof RpcError && e.data?.code) || "";
      return undefined;
    } finally {
      this.busy = false;
    }
  }

  // ---------- kontrolki ----------

  protected button(id: string, command: string, onclick: () => void, o: { key?: string; cls?: string; disabled?: boolean; pressed?: boolean } = {}) {
    const key = `${this.prefix}-${o.key ?? id}`;
    return h("button", {
      type: "button", class: o.cls ?? "", "data-testid": `${this.prefix}-${id}`, "data-command": command, title: t(`${key}.title`),
      disabled: this.busy || o.disabled, "aria-pressed": o.pressed === undefined ? undefined : String(o.pressed), onclick,
    }, t(key));
  }

  private field(id: string, el: HTMLElement, unit?: string) {
    return h("label", { class: "td-field" }, h("span", {}, t(`${this.prefix}-${id}`)), h("span", { class: "td-input" }, el, unit ? h("span", { class: "unit" }, unit) : null));
  }

  private attrs(id: string, command: string, key = id) {
    return { "data-testid": `${this.prefix}-${id}`, "data-command": command, title: t(`${this.prefix}-${key}.title`) };
  }

  protected text(id: string, command: string, value: string, set: (v: string) => void, o: { unit?: string; decimal?: boolean; disabled?: boolean; placeholder?: string; list?: string } = {}) {
    const el = h("input", { type: "text", ...this.attrs(id, command), inputmode: o.decimal ? "decimal" : undefined, class: o.decimal ? "short" : "", value, disabled: o.disabled, placeholder: o.placeholder, list: o.list, autocomplete: "off", spellcheck: "false" });
    el.addEventListener("input", () => set(el.value));
    return this.field(id, el, o.unit);
  }

  protected select(id: string, command: string, value: string, options: Option[], set: (v: string) => void, o: { disabled?: boolean; optionKey?: string } = {}) {
    const el = h("select", { ...this.attrs(id, command), disabled: o.disabled },
      ...options.map((x) => {
        const [v, label] = typeof x === "string" ? [x, t(`${o.optionKey ?? `${this.prefix}-${id}`}-${x}`)] : [x.value, x.label];
        return h("option", { value: v, selected: v === value }, label);
      }));
    el.addEventListener("change", () => set(el.value));
    return this.field(id, el);
  }

  protected check(id: string, command: string, value: boolean, set: (v: boolean) => void) {
    const el = h("input", { type: "checkbox", ...this.attrs(id, command), checked: value });
    el.addEventListener("change", () => set(el.checked));
    return h("label", { class: "td-check" }, el, h("span", {}, t(`${this.prefix}-${id}`)));
  }

  protected errorLine() {
    return h("p", { class: "error", role: "alert", "data-testid": `${this.prefix}-error` }, this.error);
  }

  /** Warstwy cięcia jako pozycje listy. */
  protected layerOptions(): Option[] {
    return (this.host.scene?.layers ?? []).filter((l) => l.role === "cut").map((l) => ({ value: String(l.index), label: `${String(l.index).padStart(2, "0")} ${l.name}` }));
  }

  /** Liczba z pola; puste = `null`, błędna = wyjątek z nazwą pola. */
  protected number(id: string, text: string): number | null {
    if (!text.trim()) return null;
    const v = parseNum(text);
    if (v === null) throw new Error(t("td-bad-number", { field: t(`${this.prefix}-${id}`) }));
    return v;
  }
}
