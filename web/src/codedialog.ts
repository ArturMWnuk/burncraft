// Okno „Kod” (M4.5, ADR 0020 §2): kody kreskowe, kody 2D i znaczniki. Zmiany to polecenia
// `code.add` i `code.set`, a podgląd liczy `code.preview`.

import { h, num } from "./dom";
import { getLang, t } from "./i18n";
import type { SceneObject } from "./scene";
import { ToolDialog, ToolDialogHost } from "./tooldialog";

const NS = "http://www.w3.org/2000/svg";
const local = (v: number) => (getLang() === "pl" ? num(v).replace(".", ",") : num(v));

interface Kind {
  symbology: string;
  name: string;
  linear: boolean;
  quiet: [number, number, number];
  corrections: string[];
  families: string[];
  optional_check: boolean;
  example: string;
}

interface Result {
  id: number;
  size: [number, number];
  modules: [number, number];
  text: string;
  problem: string | null;
  warnings: { code: string; message: string }[];
}

interface Info extends Result {
  variable: boolean;
  spec: {
    symbology: string;
    data: string;
    module: number;
    height: number;
    quiet?: number | null;
    invert: boolean;
    compensation: number;
    correction?: string | null;
    columns?: number | null;
    check: boolean;
    family?: string | null;
  };
}

interface Preview extends Omit<Result, "id" | "warnings"> {
  d: string;
}

type Num = "module" | "height" | "quiet" | "compensation" | "columns";

interface Values extends Record<Num, string> {
  symbology: string;
  data: string;
  correction: string;
  family: string;
  invert: boolean;
  check: boolean;
  variable: boolean;
}

export class CodeDialog extends ToolDialog {
  private kinds: Kind[] = [];
  private info: Info | null = null;
  private v: Values = this.read(null);
  private changed = false;
  private timer = 0;
  private asked = 0;
  private shown: { problem: string; preview: Preview | null } = { problem: "", preview: null };
  private picture = document.createElementNS(NS, "svg");

  constructor(host: ToolDialogHost) {
    super(host, "code", "codedlg", "code.close");
    this.picture.setAttribute("class", "code-picture");
    this.picture.setAttribute("role", "img");
  }

  open() {
    this.info = null;
    this.changed = false;
    this.shown = { problem: "", preview: null };
    this.v = this.read(null);
    this.show();
    void this.load();
    return {};
  }

  close() {
    clearTimeout(this.timer);
    this.asked++;
    return super.close();
  }

  refresh() {
    if (this.root && !this.busy && !this.changed) void this.load();
  }

  private target(): SceneObject | undefined {
    const sel = new Set(this.host.scene?.selection ?? []);
    return this.host.scene?.objects.find((o) => o.type === "code" && sel.has(o.id));
  }

  private read(i: Info | null): Values {
    const s = i?.spec;
    const opt = (n: number | null | undefined) => (n === null || n === undefined ? "" : local(n));
    return {
      symbology: s?.symbology ?? "qr",
      data: s?.data ?? "",
      module: local(s?.module ?? 0.5),
      height: local(s?.height ?? 15),
      quiet: opt(s?.quiet),
      compensation: local(s?.compensation ?? 0),
      columns: opt(s?.columns),
      correction: s?.correction ?? "",
      family: s?.family ?? "",
      invert: s?.invert ?? false,
      check: s?.check ?? false,
      variable: i?.variable ?? false,
    };
  }

  private async load() {
    try {
      if (!this.kinds.length) this.kinds = (await this.host.rpc.execute<{ codes: Kind[] }>("code.list")).codes;
      const o = this.target();
      const info = o ? await this.host.rpc.execute<Info>("code.info", { id: o.id }) : null;
      if (!this.root || this.changed) return this.render();
      this.info = info;
      this.v = this.read(info);
    } catch (e) {
      this.error = String((e as Error).message ?? e);
    }
    this.render();
    this.later(0);
  }

  private get kind(): Kind | undefined {
    return this.kinds.find((k) => k.symbology === this.v.symbology);
  }

  private set<K extends keyof Values>(k: K, v: Values[K]) {
    this.v[k] = v;
    this.changed = true;
    this.later();
  }

  private params(): Record<string, unknown> {
    const { v, kind } = this;
    const need = (k: Num) => {
      const n = this.number(k, v[k]);
      if (n === null) throw new Error(t("td-bad-number", { field: t(`code-${k}`) }));
      return n;
    };
    return {
      symbology: v.symbology,
      data: v.data,
      module: need("module"),
      height: need("height"),
      quiet: this.number("quiet", v.quiet),
      compensation: need("compensation"),
      columns: v.symbology === "pdf417" ? this.number("columns", v.columns) : null,
      correction: kind?.corrections.includes(v.correction) ? v.correction : null,
      family: kind?.families.includes(v.family) ? v.family : null,
      check: !!kind?.optional_check && v.check,
      invert: v.invert,
      variable: v.variable,
    };
  }

  private async apply() {
    let p: Record<string, unknown>;
    try {
      p = this.params();
    } catch (e) {
      this.error = (e as Error).message;
      return this.render();
    }
    this.changed = false;
    const id = this.info?.id;
    let r: Result | undefined;
    if (id === undefined) {
      const [w, ht] = this.host.scene?.workspace ?? [100, 100];
      r = await this.call<Result>("code.add", { ...p, x: w / 4, y: ht / 4 });
    } else {
      r = await this.call<Result>("code.set", { id, ...p });
    }
    if (!r) {
      this.changed = true;
      return this.render();
    }
    // nowy kod zostaje zaznaczony, więc następne zmiany dotyczą jego
    if (id === undefined) await this.host.rpc.execute("selection.set", { ids: [r.id] });
    await this.host.refresh();
    await this.load();
  }

  private later(ms = 150) {
    clearTimeout(this.timer);
    this.timer = window.setTimeout(() => void this.preview(), ms);
  }

  private async preview() {
    const n = ++this.asked;
    if (!this.root) return;
    let p: Preview | null = null;
    let problem = "";
    try {
      if (this.v.data) p = await this.host.rpc.execute<Preview>("code.preview", this.params());
      problem = p?.problem ?? "";
    } catch (e) {
      problem = String((e as Error).message ?? e);
    }
    if (n !== this.asked || !this.box) return;
    const g = document.createElementNS(NS, "g");
    const [w, ht] = p?.problem ? [1, 1] : (p?.size ?? [1, 1]);
    g.setAttribute("transform", `translate(0,${ht}) scale(1,-1)`);
    const path = document.createElementNS(NS, "path");
    path.setAttribute("d", p?.d ?? "");
    g.append(path);
    this.picture.setAttribute("viewBox", `0 0 ${w} ${ht}`);
    this.picture.replaceChildren(g);
    this.shown = { problem, preview: p?.problem ? null : p };
    this.notes();
  }

  /** Opis podglądu; wraca po każdym przerysowaniu okna. */
  private notes() {
    const { problem, preview: p } = this.shown;
    this.put("code-problem", problem);
    this.put("code-size", p ? t("code-size-text", { w: local(p.size[0]), h: local(p.size[1]), mw: p.modules[0], mh: p.modules[1] }) : "");
    this.put("code-encoded", p?.text ? t("code-encoded", { text: p.text }) : "");
  }

  protected render() {
    super.render();
    this.notes();
  }

  private put(id: string, text: string) {
    const e = this.box?.querySelector(`[data-testid="${id}"]`);
    if (e) e.textContent = text;
  }

  protected view(): (Node | string)[] {
    const { v, kind } = this;
    const cmd = this.info ? "code.set" : "code.add";
    const field = (k: Num, unit?: string, placeholder?: string) => this.text(k, cmd, v[k], (x) => this.set(k, x), { decimal: true, unit, placeholder });
    const flag = (k: "invert" | "check" | "variable") => this.check(k, cmd, v[k], (x) => this.set(k, x));
    const area = h("textarea", { "data-testid": "code-data", "data-command": cmd, title: t("code-data.title"), "aria-label": t("code-data"), rows: 3, spellcheck: "false", placeholder: kind?.example });
    area.value = v.data;
    area.addEventListener("input", () => this.set("data", area.value));
    const quiet = kind ? local(Math.max(...kind.quiet)) : "";
    return [
      h("div", { class: "img-body" },
        h("div", { class: "img-side", "data-scroll": "code-side" },
          h("fieldset", { class: "td-group" }, h("legend", {}, t("code-group-data")),
            this.select("symbology", cmd, v.symbology, this.kinds.map((k) => ({ value: k.symbology, label: k.name })), (x) => {
              this.set("symbology", x);
              this.render();
            }),
            area, flag("variable"), h("p", { class: "muted" }, t("code-variable-help"))),
          h("fieldset", { class: "td-group" }, h("legend", {}, t("code-group-size")),
            field("module", "mm"),
            kind?.linear ? field("height", "mm") : null,
            field("quiet", t("code-modules"), quiet)),
          h("fieldset", { class: "td-group" }, h("legend", {}, t("code-group-burn")),
            flag("invert"), field("compensation", "mm")),
          kind && (kind.corrections.length || kind.families.length || kind.optional_check)
            ? h("fieldset", { class: "td-group" }, h("legend", {}, t("code-group-more")),
              kind.corrections.length ? this.select("correction", cmd, v.correction || kind.corrections[0], kind.corrections.map((c) => ({ value: c, label: c })), (x) => this.set("correction", x)) : null,
              kind.symbology === "pdf417" ? field("columns", undefined, t("code-auto")) : null,
              kind.families.length ? this.select("family", cmd, v.family || kind.families[0], kind.families.map((c) => ({ value: c, label: c })), (x) => this.set("family", x)) : null,
              kind.optional_check ? flag("check") : null)
            : null),
        h("div", { class: "img-preview" },
          this.picture,
          h("p", { class: "error", "data-testid": "code-problem" }),
          h("p", { class: "muted", "data-testid": "code-size" }),
          h("p", { class: "muted code-encoded", "data-testid": "code-encoded" }),
          h("ul", { class: "code-warnings", "data-testid": "code-warnings" }, ...(this.info?.warnings ?? []).map((w) => h("li", { "data-code": w.code }, w.message))),
          h("p", { class: "muted" }, this.info ? t("code-editing") : t("code-new")))),
      this.errorLine(),
      h("div", { class: "row" },
        h("span", { class: "grow" }),
        this.button("apply", cmd, () => void this.apply(), { cls: "primary", key: this.info ? "apply" : "add" }),
        this.button("close", "code.close", () => this.host.exec("code.close"))),
    ];
  }
}
