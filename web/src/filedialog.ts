// Okno plików: Otwórz, Importuj, Zapisz jako, Eksport. Foldery i pliki podaje host
// (`gui.browse`), a okno zwraca pełną ścieżkę — plik otwiera albo zapisuje
// polecenie rejestru (file.open, file.save, …). Pole nazwy przyjmuje też
// wpisaną albo wklejoną ścieżkę.

import { confirmDialog } from "./dialogs";
import { h } from "./dom";
import { formatSize } from "./files";
import { getLang, t } from "./i18n";
import { icon } from "./icons";
import type { Rpc } from "./rpc";

export interface FileType {
  label: string;
  /** Rozszerzenia bez kropki; pierwsze jest dopisywane przy zapisie. */
  ext: string[];
}

export interface FileDialogOptions {
  title: string;
  /** Tekst przycisku zatwierdzenia. */
  action: string;
  save: boolean;
  /** Wybór folderu: wynikiem jest otwarty folder, a pliki są tylko pokazane. */
  folder?: boolean;
  types: FileType[];
  /** Proponowana nazwa przy zapisie. */
  name?: string;
  /** Polecenie rejestru, które dostanie ścieżkę (REQ-01-029). */
  command: string;
}

export interface FileDialogHost {
  rpc: Rpc;
  modal: boolean;
}

interface Entry {
  name: string;
  path: string;
  dir: boolean;
  size: number;
  modified: number;
}

interface Listing {
  dir: string;
  parent: string | null;
  places: { id: string; path: string }[];
  entries: Entry[];
  truncated: boolean;
}

const RECENT_KEY = "bc.recentFiles";
const DIR_KEY = "bc.fileDir";
const PLACE_ICONS: Record<string, string> = { home: "home", desktop: "desktop", documents: "folder", downloads: "downloads", drive: "drive" };

/** Pamięć przeglądarki bywa niedostępna — wtedy okno działa bez ostatnich plików. */
function load<T>(key: string, def: T): T {
  try {
    const v = localStorage.getItem(key);
    return v ? (JSON.parse(v) as T) : def;
  } catch {
    return def;
  }
}

function store(key: string, v: unknown) {
  try {
    localStorage.setItem(key, JSON.stringify(v));
  } catch {
    // tylko wygoda
  }
}

export function recentFiles(): string[] {
  const l = load<unknown>(RECENT_KEY, []);
  return Array.isArray(l) ? l.filter((x): x is string => typeof x === "string") : [];
}

export function rememberFile(path: string) {
  store(RECENT_KEY, [path, ...recentFiles().filter((p) => p !== path)].slice(0, 6));
}

const splitPath = (p: string) => {
  const i = Math.max(p.lastIndexOf("/"), p.lastIndexOf("\\"));
  return { dir: i < 0 ? "" : p.slice(0, i + 1), name: p.slice(i + 1) };
};
const joinPath = (dir: string, name: string) => (/[\\/]$/.test(dir) ? dir + name : dir + (dir.includes("\\") ? "\\" : "/") + name);

/** Pokazuje okno i zwraca ścieżkę albo `null` (anulowano). */
export function fileDialog(host: FileDialogHost, o: FileDialogOptions): Promise<string | null> {
  return new Promise((resolve) => {
    let type = o.types[0];
    let list: Listing | null = null;
    let selected: string | null = null;
    let busy = false;
    host.modal = true;

    const error = h("p", { class: "error", role: "alert", "data-testid": "file-error" });
    const dirInput = h("input", { type: "text", "data-testid": "file-dir", title: t("file-dir"), "aria-label": t("file-dir"), spellcheck: "false", autocomplete: "off" });
    const nameInput = h("input", { type: "text", "data-testid": "file-name", title: t("file-name"), "aria-label": t("file-name"), value: o.name ?? "", spellcheck: "false", autocomplete: "off" });
    const up = h("button", { "data-testid": "file-up", title: t("file-up"), "aria-label": t("file-up"), onclick: () => list?.parent && void go(list.parent) }, icon("up"));
    const side = h("nav", { class: "fd-places", "aria-label": t("file-places") });
    const rows = h("div", { class: "fd-list", role: "listbox", "aria-label": t("file-list"), "data-testid": "file-list" });
    const types = h("select", { "data-testid": "file-type", title: t("file-type"), "aria-label": t("file-type"), disabled: o.types.length < 2,
      onchange: () => {
        type = o.types[types.selectedIndex];
        // zmiana typu przy zapisie zmienia też rozszerzenie wpisanej nazwy
        if (o.save && nameInput.value) nameInput.value = withExt(nameInput.value.replace(/\.[^.\\/]+$/, ""));
        if (list) void go(list.dir);
      } }, ...o.types.map((x) => h("option", {}, x.label)));
    const ok = h("button", { class: "primary", "data-testid": "file-ok", "data-command": o.command, title: o.action, onclick: () => void accept() }, o.action);
    const box = h("div", { class: "dialog file-dialog", role: "dialog", "aria-modal": "true", "aria-label": o.title, "data-testid": "file-dialog" },
      h("h2", {}, o.title),
      h("div", { class: "row fd-path" }, up, dirInput),
      h("div", { class: "fd-body" }, side, rows),
      error,
      h("div", { class: "row fd-name", hidden: !!o.folder }, h("span", {}, t("file-name")), nameInput, types),
      h("div", { class: "row end" },
        h("button", { "data-testid": "file-cancel", title: t("dialog-cancel"), onclick: () => finish(null) }, t("dialog-cancel")), ok));
    const root = h("div", { class: "dialog-backdrop" }, box);

    const finish = (path: string | null) => {
      root.remove();
      host.modal = false;
      resolve(path);
    };
    // wpisane rozszerzenie innego z oferowanych typów też wybiera format
    const withExt = (name: string) => (o.types.some((y) => y.ext.some((x) => name.toLowerCase().endsWith(`.${x}`))) ? name : `${name}.${type.ext[0]}`);
    const browse = (dir?: string, ext: string[] = type.ext) => host.rpc.call<Listing>("gui.browse", { ...(dir ? { dir } : {}), ext });
    const fail = (e: unknown) => (error.textContent = String((e as Error).message ?? e));

    // liczy się tylko najnowsze żądanie: spóźniona odpowiedź nie nadpisuje wpisanego folderu
    let request = 0;
    // …ani tekstu, który użytkownik właśnie wpisuje (`opening` = wczytanie przy otwarciu okna)
    let edited = false;
    // ostatni folder się nie wczytał: nazwa bez ścieżki nie ma dokąd trafić
    let failed = false;
    // wczytywanie folderu w toku: zatwierdzenie nazwy czeka, żeby nie użyć poprzedniego folderu
    let loading: Promise<void> = Promise.resolve();
    const go = (dir?: string, opening = false) => (loading = fetchDir(dir, opening));
    const fetchDir = async (dir?: string, opening = false) => {
      const mine = ++request;
      if (!opening) edited = false;
      try {
        const l = await browse(dir);
        if (mine !== request) return;
        list = l;
        error.textContent = "";
        failed = false;
        selected = null;
        store(DIR_KEY, list.dir);
        render();
      } catch (e) {
        if (mine !== request) return;
        failed = true;
        fail(e);
      }
    };

    const accept = async () => {
      if (busy) return;
      // wpisany folder liczy się też bez Entera
      if (o.folder) return void ((edited && dirInput.value.trim()) || list ? finish((edited && dirInput.value.trim()) || list!.dir) : dirInput.focus());
      busy = true;
      for (let seen; seen !== loading; ) await (seen = loading);
      busy = false;
      if (!root.isConnected) return;
      const typed = nameInput.value.trim().replace(/^"(.*)"$/, "$1");
      const entry = list?.entries.find((e) => e.name === typed);
      if (entry?.dir) return void go(entry.path);
      if (!typed) return void nameInput.focus();
      if (failed && !splitPath(typed).dir) return void dirInput.focus();
      const path = splitPath(typed).dir ? typed : list ? joinPath(list.dir, typed) : typed;
      if (!o.save) return finish(path);
      busy = true;
      try {
        const full = withExt(path);
        const { dir, name } = splitPath(full);
        // istniejący plik: pytanie przed nadpisaniem (na Windows wielkość liter bez znaczenia)
        const there = (await browse(dir || ".", [])).entries.some((e) => !e.dir && e.name.toLowerCase() === name.toLowerCase());
        if (there) {
          const yes = await confirmDialog(t("file-overwrite", { name }), t("file-overwrite-yes"));
          host.modal = true;
          if (!yes) return void nameInput.focus();
        }
        finish(full);
      } catch (e) {
        fail(e);
      } finally {
        busy = false;
      }
    };

    const place = (path: string, label: string, ic: string, testid: string, onclick: () => void) =>
      h("button", { title: path, "data-testid": testid, "aria-current": String(list?.dir === path), onclick }, icon(ic), h("span", {}, label));

    const render = () => {
      if (!list) return;
      const l = list;
      if (!edited) dirInput.value = l.dir;
      up.disabled = !l.parent;
      const recent = o.save || o.folder ? [] : recentFiles().filter((p) => type.ext.some((x) => p.toLowerCase().endsWith(`.${x}`)));
      side.replaceChildren(
        ...(recent.length ? [h("h3", {}, t("file-recent")), ...recent.map((p, i) => place(p, splitPath(p).name, "recent", `file-recent-${i}`, () => finish(p)))] : []),
        h("h3", {}, t("file-places")),
        ...l.places.map((p, i) => place(p.path, p.id === "drive" ? p.path : t(`file-place-${p.id}`), PLACE_ICONS[p.id] ?? "folder", `file-place-${i}`, () => void go(p.path))));
      const date = new Intl.DateTimeFormat(getLang(), { dateStyle: "short", timeStyle: "short" });
      rows.replaceChildren(
        ...l.entries.map((e, i) => {
          const pick = () => {
            selected = e.path;
            nameInput.value = e.name;
            for (const r of rows.children) r.setAttribute("aria-selected", String(r === row));
          };
          const enter = () => (e.dir ? void go(e.path) : (pick(), o.folder || void accept()));
          const row = h("button", { class: "fd-row", role: "option", title: e.path, "aria-selected": String(selected === e.path), "data-testid": `file-row-${i}`, "data-dir": String(e.dir),
            onclick: pick, ondblclick: enter,
            onkeydown: (k: KeyboardEvent) => {
              if (k.key !== "Enter") return;
              k.preventDefault();
              enter();
            } },
            icon(e.dir ? "folder" : "file"), h("span", { class: "n" }, e.name),
            h("span", { class: "d" }, e.modified ? date.format(e.modified * 1000) : ""), h("span", { class: "s" }, e.dir ? "" : formatSize(e.size)));
          return row;
        }),
        ...(l.entries.length ? [] : [h("p", { class: "empty" }, t("file-empty", { types: type.ext.map((x) => `.${x}`).join(", ") }))]),
        ...(l.truncated ? [h("p", { class: "muted" }, t("file-truncated"))] : []));
      rows.scrollTop = 0;
    };

    // od wejścia do pola, nie od pierwszego znaku: inaczej podmiana trafia między zaznaczenie a wpisanie
    for (const ev of ["focus", "input"]) dirInput.addEventListener(ev, () => (edited = true));
    dirInput.addEventListener("keydown", (e: KeyboardEvent) => {
      if (e.key === "Enter") void go(dirInput.value);
    });
    nameInput.addEventListener("keydown", (e: KeyboardEvent) => {
      if (e.key === "Enter") void accept();
    });
    root.addEventListener("keydown", (e: KeyboardEvent) => {
      e.stopPropagation();
      if (e.key === "Escape") finish(null);
    });
    document.body.append(root);
    if (o.folder) ok.focus();
    else {
      nameInput.focus();
      nameInput.select();
    }
    // folder ostatnio używany w tym oknie; gdy zniknął — folder dokumentu albo użytkownika
    void (async () => {
      const last = load<unknown>(DIR_KEY, null);
      if (typeof last === "string") await go(last, true);
      if (!list && request < 2) await go(undefined, true);
    })();
  });
}
