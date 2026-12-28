// M4.6 (ADR 0021): okno „Biblioteka grafik”, wspólna biblioteka materiałów, mapy głębi,
// usuwanie tła, import i eksport PDF.

import { expect, Page, test } from "@playwright/test";
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { bc, objects, pickPath, resetDocument } from "./helpers";
import { png } from "./png";

const DIR = join(tmpdir(), `bc-e2e-library-${process.pid}`);

const run = <T = any>(page: Page, id: string, params: unknown = {}) => bc<T>(page, `(b) => b.rpc.execute(${JSON.stringify(id)}, ${JSON.stringify(params)})`);

async function lang(page: Page, l: string) {
  await bc(page, `async (b) => { await b.rpc.execute("prefs.set", { key: "ui.lang", value: "${l}" }); await b.loadPrefs(); }`);
}

const untitled = (page: Page, dialog: string) => bc<string[]>(page, `(b) => [...document.querySelectorAll('[data-testid="${dialog}"] :is(button, input, select, textarea)')]
  .filter((e) => !b.commands.has(e.dataset.command ?? "") || !(e.getAttribute("title") ?? "").trim() || (e.getAttribute("title") ?? "").includes(".title"))
  .map((e) => e.dataset.testid + " " + e.dataset.command)`);

async function clean(page: Page) {
  await bc(page, async (b) => {
    const l = await b.rpc.execute("library.list", {});
    for (const f of l.folders) if (!f.own) await b.rpc.execute("library.folders", { remove: f.path });
    for (const i of l.items) if (i.own) await b.rpc.execute("library.remove", { path: i.path });
    await b.rpc.execute("material.remote_set", { remote: null });
    const m = await b.rpc.execute("material.list", {});
    if (m.entries.length) await b.rpc.execute("material.delete", { ids: m.entries.map((e: any) => e.id) });
  });
}

const total = (page: Page) => run(page, "library.list").then((l) => l.total);

test.beforeAll(() => mkdirSync(DIR, { recursive: true }));
test.afterAll(() => rmSync(DIR, { recursive: true, force: true }));

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => localStorage.clear());
  await resetDocument(page);
  await lang(page, "pl");
  await clean(page);
});

test.afterEach(async ({ page }) => {
  await clean(page);
  await lang(page, "pl");
});

test("req_03_044_art_library_window", async ({ page }) => {
  const r = await run<{ id: number }>(page, "shape.ellipse", { cx: 30, cy: 30, rx: 20, ry: 20 });
  await run(page, "selection.set", { ids: [r.id] });
  await bc(page, (b) => b.refresh());
  await page.getByTestId("library-btn").click();
  await expect(page.getByTestId("lib-empty")).toBeVisible();
  // zapis zaznaczenia z kategorią
  await page.getByTestId("lib-new-name").fill("Żółty krąg");
  await page.getByTestId("lib-new-category").fill("Kształty/Proste");
  await page.getByTestId("lib-save").click();
  await expect(page.getByTestId("lib-name-shown")).toHaveText("Żółty krąg");
  await expect(page.locator(".lib-tile img")).toHaveAttribute("src", /^data:image\/png/);
  await expect(page.getByTestId("lib-size")).toContainText("mm");
  // ta sama nazwa: pytanie, rezygnacja niczego nie zmienia
  await page.getByTestId("lib-new-name").fill("Żółty krąg");
  await page.getByTestId("lib-save").click();
  await page.getByTestId("confirm-no").click();
  expect(await total(page)).toBe(1);
  // plik z dysku
  const svg = join(DIR, "kot.svg");
  writeFileSync(svg, `<svg xmlns="http://www.w3.org/2000/svg" width="10mm" height="5mm" viewBox="0 0 10 5"><path d="M0 0H10V5Z"/></svg>`);
  await page.getByTestId("lib-add").click();
  await pickPath(page, svg);
  await expect(page.getByTestId("lib-name-shown")).toHaveText("kot");
  await expect(page.locator(".lib-tile")).toHaveCount(2);
  // wyszukiwanie bez polskich znaków
  await page.getByTestId("lib-search").fill("zolty");
  await expect(page.locator(".lib-tile")).toHaveCount(1);
  await page.getByTestId("lib-search").fill("");
  await expect(page.locator(".lib-tile")).toHaveCount(2);
  expect(await untitled(page, "lib-dialog")).toEqual([]);
  // wstawienie: środek obszaru roboczego, podana szerokość
  await page.locator(".lib-tile", { hasText: "kot" }).click();
  await page.getByTestId("lib-width").fill("40");
  await page.getByTestId("lib-insert").click();
  await expect(page.getByTestId("lib-dialog")).toBeHidden();
  await expect.poll(() => objects(page)).toBe(2);
  const size = await bc<number[]>(page, `(b) => { const p = b.scene.objects[1].polylines.flat(); const x = p.filter((_, i) => i % 2 === 0); return [Math.max(...x) - Math.min(...x), (Math.max(...x) + Math.min(...x)) / 2, b.scene.workspace[0] / 2]; }`);
  expect(size[0]).toBeCloseTo(40, 3);
  expect(size[1]).toBeCloseTo(size[2], 3);
  // zmiana nazwy i usunięcie
  await page.getByTestId("library-btn").click();
  await page.locator(".lib-tile", { hasText: "kot" }).click();
  await page.getByTestId("lib-name").fill("kocur");
  await page.getByTestId("lib-category").fill("Zwierzęta");
  await page.getByTestId("lib-change").click();
  await expect(page.locator(".lib-places")).toContainText("Zwierzęta");
  await page.getByTestId("lib-remove").click();
  await page.getByTestId("confirm-yes").click();
  await expect(page.locator(".lib-tile")).toHaveCount(1);
  expect(existsSync(svg)).toBe(true);
  await lang(page, "en");
  await expect(page.getByTestId("lib-insert")).toHaveCount(0);
  await expect(page.locator(".library h2")).toHaveText("Art library");
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("lib-dialog")).toBeHidden();
});

test("req_03_044_user_folder", async ({ page }) => {
  const dir = join(DIR, "moje wzory");
  mkdirSync(join(dir, "logo"), { recursive: true });
  writeFileSync(join(dir, "logo", "znak.png"), png(40, 20, (x) => x * 6));
  writeFileSync(join(dir, "zepsuty.svg"), "<svg");
  await page.getByTestId("library-btn").click();
  await page.getByTestId("lib-folder-add").click();
  await page.getByTestId("file-dir").fill(dir);
  await page.getByTestId("file-ok").click();
  await expect(page.locator(".lib-tile")).toHaveCount(2);
  await page.locator(".lib-places button", { hasText: "logo" }).click();
  await expect(page.locator(".lib-tile")).toHaveCount(1);
  await page.locator(".lib-tile").click();
  // cudzych plików okno nie zmienia
  await expect(page.getByTestId("lib-remove")).toHaveCount(0);
  await page.getByTestId("lib-all").click();
  await expect(page.locator(".lib-tile", { hasText: "zepsuty" })).toContainText("brak podglądu");
  await page.getByTestId("lib-drop-1").click();
  await expect(page.getByTestId("lib-empty")).toBeVisible();
  expect(existsSync(join(dir, "logo", "znak.png"))).toBe(true);
});

test("req_07_093_shared_material_library", async ({ page }) => {
  const dir = join(DIR, "wspolny");
  mkdirSync(dir, { recursive: true });
  await run(page, "material.save", { entry: { material: "Sklejka", thickness: 3, operation: "Cięcie", settings: { mode: "line", speed: 12, power_max: 60, power_min: 30, passes: 1, params: {} } } });
  await page.getByTestId("tb-materials").click();
  await page.getByTestId("mat-shared").click();
  await page.getByTestId("mat-location").fill(dir);
  await page.getByTestId("mat-sync-check").click();
  await expect(page.getByTestId("mat-sync-result")).toContainText("Do wspólnej: nowe 1");
  expect(existsSync(join(dir, "burncraft-materials.json"))).toBe(false);
  await page.getByTestId("mat-sync").click();
  await expect(page.getByTestId("mat-message")).toHaveText("Biblioteki są takie same.");
  await expect(page.getByTestId("mat-last-sync")).toContainText("Ostatnia synchronizacja");
  // drugi komputer dopisuje wpis do wspólnego pliku
  const file = join(dir, "burncraft-materials.json");
  const shared = JSON.parse(readFileSync(file, "utf8"));
  shared.entries.push({ ...shared.entries[0], id: "drugi-komputer", material: "Akryl" });
  writeFileSync(file, JSON.stringify(shared));
  await page.getByTestId("mat-sync").click();
  await expect(page.getByTestId("mat-sync-result")).toContainText("Pobrano: nowe 1");
  await expect(page.getByTestId("mat-tree")).toContainText("Akryl");
  expect(await untitled(page, "mat-dialog")).toEqual([]);
  // zły adres: komunikat, a wpisane dane zostają
  await page.getByTestId("mat-kind").selectOption("http");
  await page.getByTestId("mat-location").fill("http://serwer.example/m.json");
  await page.getByTestId("mat-sync").click();
  await expect(page.getByTestId("mat-error")).toContainText("https://");
  await expect(page.getByTestId("mat-location")).toHaveValue("http://serwer.example/m.json");
  expect(await untitled(page, "mat-dialog")).toEqual([]);
  await page.getByTestId("mat-disconnect").click();
  await expect(page.getByTestId("mat-message")).toHaveText("Odłączono wspólną bibliotekę.");
  expect((await run(page, "material.list")).total).toBe(2);
});

const image = (page: Page) => bc<any>(page, async (b) => {
  const o = b.scene.objects.find((o: any) => o.type === "image");
  return o ? (await b.rpc.execute("image.info", { id: o.id })).settings : null;
});

test("req_02_022_depth_map_window", async ({ page }) => {
  const f = join(DIR, "moneta.png");
  writeFileSync(f, png(120, 120, (x, y) => Math.min(255, Math.max(0, Math.round(Math.hypot(x - 60, y - 60) * 6 - 60)))));
  await page.getByTestId("tb-images").click();
  await page.getByTestId("img-insert-depth").click();
  await pickPath(page, f);
  await expect.poll(() => image(page).then((s) => s?.mode)).toBe("depth");
  // od razu widać relief i ostrzeżenie o 8 bitach
  await expect(page.getByTestId("img-relief")).toBeChecked();
  await expect(page.getByTestId("img-grid")).toContainText("Głębokość od 0 do 1 mm");
  await expect(page.getByTestId("img-message")).toContainText("256");
  await page.getByTestId("img-depth-relief").fill("2,5");
  await page.getByTestId("img-depth-relief").press("Enter");
  await expect(page.getByTestId("img-grid")).toContainText("2,5 mm");
  await page.getByTestId("img-mode").selectOption("slice");
  await page.getByTestId("img-depth-slices").fill("8");
  await page.getByTestId("img-depth-slices").press("Enter");
  await page.getByTestId("img-depth-follow_focus").check();
  await expect.poll(() => image(page).then((s) => [s.mode, s.depth.relief, s.depth.slices, s.depth.follow_focus])).toEqual(["slice", 2.5, 8, true]);
  await page.getByTestId("img-relief").uncheck();
  await expect(page.getByTestId("img-grid")).toContainText("×");
  expect(await untitled(page, "img-dialog")).toEqual([]);
});

test("req_06_031_background_button", async ({ page }) => {
  test.setTimeout(90_000);
  const f = join(DIR, "kula.png");
  writeFileSync(f, png(160, 120, (x, y) => (Math.hypot(x - 80, y - 60) < 35 ? 40 + x / 4 : 215 + y / 8)));
  await run(page, "image.place", { path: f, x: 10, y: 10, width: 80 });
  await expect.poll(() => objects(page)).toBe(1);
  await page.getByTestId("tb-images").click();
  await expect(page.getByTestId("img-bg-info")).toContainText("wbudowany");
  await page.getByTestId("img-bg-cut").fill("300");
  await page.getByTestId("img-bg-remove").click();
  await expect(page.getByTestId("img-error")).toContainText("1–254");
  await page.getByTestId("img-bg-cut").fill("128");
  await page.getByTestId("img-bg-remove").click();
  // koło zajmuje 20% obrazu
  await expect(page.getByTestId("img-message")).toHaveText(/Zostało (1[6-9]|2[0-4])% obrazu/, { timeout: 60_000 });
  await run(page, "edit.undo");
  expect(await objects(page)).toBe(1);
});

/** PDF z prostokątem o innej szerokości na każdej stronie. */
function pdf(widths: number[]): Buffer {
  const n = widths.length;
  const bodies = [
    "<< /Type /Catalog /Pages 2 0 R >>",
    `<< /Type /Pages /Count ${n} /Kids [${widths.map((_, i) => `${3 + 2 * i} 0 R`).join(" ")}] /MediaBox [0 0 300 300] >>`,
    ...widths.flatMap((w, i) => {
      const s = `10 10 ${w} 20 re S`;
      return [`<< /Type /Page /Parent 2 0 R /Contents ${4 + 2 * i} 0 R >>`, `<< /Length ${s.length} >>\nstream\n${s}\nendstream`];
    }),
  ];
  let out = "%PDF-1.4\n";
  const at = bodies.map((b, i) => {
    const p = out.length;
    out += `${i + 1} 0 obj\n${b}\nendobj\n`;
    return p;
  });
  const x = out.length;
  out += `xref\n0 ${bodies.length + 1}\n0000000000 65535 f \n${at.map((p) => `${String(p).padStart(10, "0")} 00000 n \n`).join("")}trailer\n<< /Size ${bodies.length + 1} /Root 1 0 R >>\nstartxref\n${x}\n%%EOF\n`;
  return Buffer.from(out, "latin1");
}

const width = (page: Page) => bc<number>(page, (b) => {
  const p = b.scene.objects[0].polylines.flat();
  const x = p.filter((_: number, i: number) => i % 2 === 0);
  return Math.max(...x) - Math.min(...x);
});

test("req_02_077_pdf_import_asks_for_page", async ({ page }) => {
  const f = join(DIR, "dwie.pdf");
  writeFileSync(f, pdf([72, 144]));
  await page.getByTestId("tb-file.import").click();
  await pickPath(page, f);
  await expect(page.getByTestId("page-dialog")).toContainText("2 stron");
  await page.getByTestId("page-number").fill("2");
  await page.getByTestId("page-ok").click();
  await expect.poll(() => objects(page)).toBe(1);
  expect(await width(page)).toBeCloseTo(50.8, 2);
  // rezygnacja niczego nie wczytuje, a jedna strona wchodzi bez pytania
  await page.getByTestId("tb-file.import").click();
  await pickPath(page, f);
  await page.getByTestId("page-cancel").click();
  await expect(page.getByTestId("page-dialog")).toBeHidden();
  expect(await objects(page)).toBe(1);
  writeFileSync(join(DIR, "jedna.pdf"), pdf([72]));
  await page.getByTestId("tb-file.import").click();
  await pickPath(page, join(DIR, "jedna.pdf"));
  await expect.poll(() => objects(page)).toBe(2);
});

test("req_02_078_pdf_export", async ({ page }) => {
  await run(page, "shape.rect", { x: 10, y: 10, w: 60, h: 20 });
  await expect.poll(() => objects(page)).toBe(1);
  const f = join(DIR, "wynik.pdf");
  await page.getByTestId("tb-file.export").click();
  await pickPath(page, f);
  await expect.poll(() => existsSync(f)).toBe(true);
  expect(readFileSync(f).toString("latin1").slice(0, 5)).toBe("%PDF-");
});
