// Zrzuty ekranu do procedur ręcznych M4 (docs/procedures/M4-gui-checks.md): okna Biblioteka
// materiałów (REQ-03-043), Test materiałowy i Obraz. Tylko na żądanie: BC_SCREENSHOTS=1 npx playwright test procedures-m4

import { expect, Page, test } from "@playwright/test";
import { mkdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { bc, resetDocument } from "./helpers";
import { png } from "./png";

const OUT = "../docs/procedures/img/m4";
/** Własny font testowy. */
const FONTS = join((process as unknown as { cwd(): string }).cwd(), "..", "crates", "bc-text", "tests", "fonts");

test.skip(!process.env.BC_SCREENSHOTS, "zrzuty do procedur: BC_SCREENSHOTS=1");
test.setTimeout(120_000);
test.use({ viewport: { width: 1280, height: 1300 } });

const run = <T = any>(page: Page, id: string, params: unknown = {}) => bc<T>(page, `(b) => b.rpc.execute(${JSON.stringify(id)}, ${JSON.stringify(params)})`);

async function lang(page: Page, l: string) {
  await bc(page, `async (b) => { await b.rpc.execute("prefs.set", { key: "ui.lang", value: "${l}" }); await b.loadPrefs(); }`);
}

async function clean(page: Page) {
  await bc(page, async (b) => {
    const l = await b.rpc.execute("material.list", {});
    if (l.entries.length) await b.rpc.execute("material.delete", { ids: l.entries.map((e: any) => e.id) });
  });
}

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

test("screens_m4_material_library", async ({ page }) => {
  // liczby wymyślone na potrzeby zrzutu — to nie są sprawdzone ustawienia
  const s = (mode: string, speed: number, power: number, o = {}) => ({ mode, speed, power_max: power, power_min: 10, ...o });
  const e = (material: string, thickness: number | null, operation: string, settings: unknown, o = {}) => run(page, "material.save", { entry: { material, thickness, operation, settings, source: "co2", ...o } });
  await e("Przykład A", 3, "Cięcie", s("line", 11, 11, { passes: 2, params: { kerf: 0.08 } }), { device: "Symulator GRBL", lens_focal: 50.8, note: "Dane przykładowe do zrzutu ekranu.\nNadmuch włączony." });
  await e("Przykład A", 3, "Grawer", s("fill", 111, 11));
  await e("Przykład A", 6, "Cięcie", s("line", 5, 22));
  await e("Przykład B", null, "Znakowanie", s("fill", 222, 22), { source: "fiber" });
  await page.getByTestId("tb-materials").click();
  await page.locator(".mat-ops button").first().click();
  await page.waitForTimeout(200);
  const dlg = page.locator(".dialog.materials");
  await dlg.screenshot({ path: `${OUT}/library.png` });
  await page.getByTestId("mat-edit").click();
  await page.waitForTimeout(200);
  await dlg.screenshot({ path: `${OUT}/library-edit.png` });
  await page.getByTestId("mat-cancel").click();
  await lang(page, "en");
  await page.waitForTimeout(200);
  await dlg.screenshot({ path: `${OUT}/library-en.png` });
  await page.getByTestId("mat-close").click();
  await lang(page, "pl");
  await bc(page, (b) => b.exec("layer.settings_open", { index: 0 }));
  await expect(page.getByTestId("ls-material").locator("option")).toHaveCount(5);
  await page.waitForTimeout(200);
  await page.locator(".dialog.layer-settings").screenshot({ path: `${OUT}/layer-material.png` });
});

test("screens_m4_material_test", async ({ page }) => {
  const dlg = page.locator(".dialog.mattest");
  const shot = async (kind: string, prepare?: () => Promise<void>) => {
    await resetDocument(page);
    await bc(page, `(b) => b.exec("test.open", { kind: "${kind}" })`);
    if (prepare) await prepare();
    await page.getByTestId("mt-title-text").fill("Sklejka brzozowa 3 mm, łąka");
    await page.getByTestId("mt-create").click();
    await expect(page.getByTestId("mt-result")).toBeVisible();
    await expect(page.getByTestId("mt-error")).toHaveText("");
    await dlg.evaluate((e) => e.scrollTo(0, 0));
    await page.waitForTimeout(200);
    await dlg.screenshot({ path: `${OUT}/test-${kind}.png` });
    await page.getByTestId("mt-close").click();
    await bc(page, (b) => b.exec("view.zoom_selection"));
    await run(page, "selection.clear");
    await bc(page, (b) => b.refresh());
    await page.waitForTimeout(300);
    await page.locator("#canvas").screenshot({ path: `${OUT}/plate-${kind}.png` });
  };
  await shot("grid");
  await shot("interval", () => page.getByTestId("mt-height").fill("40"));
  await shot("scan_offset", () => page.getByTestId("mt-height").fill("40"));
  await shot("focus", async () => {
    await page.getByTestId("mt-tilt").check();
    await page.getByTestId("mt-height").fill("40");
  });
  await shot("kerf", () => page.getByTestId("mt-height").fill("50"));
});

test("screens_m4_images", async ({ page }) => {
  // kula w świetle z lewej, na jasnym tle z cieniem: gładkie przejścia i ostra krawędź
  const dir = join(tmpdir(), "bc-m4-screens");
  mkdirSync(dir, { recursive: true });
  const file = join(dir, "kula.png");
  const n = 600;
  writeFileSync(file, png(n, n, (px, py) => {
    const [x, y] = [(px - n / 2) / (n * 0.36), (py - n / 2) / (n * 0.36)];
    const r2 = x * x + y * y;
    if (r2 < 1) return Math.round(25 + 225 * Math.max(0, -0.55 * x - 0.55 * y + 0.63 * Math.sqrt(1 - r2)));
    const s = Math.hypot(x - 0.35, (y - 0.95) * 3);
    return Math.round(245 - 130 * Math.max(0, 1 - s));
  }));
  const r = await run<{ id: number }>(page, "image.place", { path: file, x: 40, y: 40, width: 60 });
  await bc(page, (b) => b.refresh());
  await page.getByTestId("tb-images").click();
  const dlg = page.locator(".dialog.images");
  const shot = async (name: string) => {
    await page.waitForTimeout(500);
    await dlg.screenshot({ path: `${OUT}/${name}.png` });
  };
  await shot("image");
  await page.getByTestId("img-zoom").selectOption("0");
  await page.getByTestId("img-mode").selectOption("jarvis");
  await shot("image-whole");
  await page.getByTestId("img-zoom").selectOption("8");
  await page.getByTestId("img-spot").fill("0,15");
  await page.getByTestId("img-spot").press("Enter");
  await shot("image-spot");
  await lang(page, "en");
  await shot("image-en");
  await page.getByTestId("img-close").click();
  await lang(page, "pl");
  const e = await run<{ id: number }>(page, "shape.ellipse", { cx: 70, cy: 70, rx: 26, ry: 26 });
  await run(page, "image.mask", { id: r.id, mask_ids: [e.id] });
  await bc(page, (b) => b.exec("view.zoom_selection"));
  await bc(page, (b) => b.refresh());
  await page.waitForFunction(() => { const b = (window as any).burncraft; b.paint(); return b.tiles.pending() === 0; });
  await page.waitForTimeout(300);
  await page.locator("#canvas").screenshot({ path: `${OUT}/image-canvas.png` });
  await bc(page, (b) => b.exec("preview.open"));
  await page.waitForTimeout(1500);
  await page.locator(".dialog.preview").screenshot({ path: `${OUT}/image-job.png` });
});

test("screens_m4_advanced", async ({ page }) => {
  // liść z żyłkami wyliczony w teście: ostry obrys, otwory i odcienie
  const dir = join(tmpdir(), "bc-m4-screens");
  mkdirSync(dir, { recursive: true });
  const file = join(dir, "lisc.png");
  const n = 600;
  writeFileSync(file, png(n, n, (px, py) => {
    const [x, y] = [(px - n / 2) / (n * 0.42), (py - n / 2) / (n * 0.42)];
    const half = 0.62 * (1 - x * x) * (1 + 0.25 * x);
    if (Math.abs(x) >= 1 || Math.abs(y) > half) return 250;
    const vein = Math.min(Math.abs(y), Math.abs((((x + Math.abs(y) * 0.8) * 5) % 1 + 1) % 1 - 0.5) / 5);
    return vein < 0.02 ? 250 : Math.round(30 + 110 * (Math.abs(y) / half));
  }));
  await run(page, "image.place", { path: file, x: 40, y: 40, width: 60, settings: { mode: "halftone", halftone: { lpi: 30 }, curve: [[0, 0], [70, 130], [255, 255]] } });
  await bc(page, (b) => b.refresh());
  await page.getByTestId("tb-images").click();
  await page.getByTestId("img-zoom").selectOption("2");
  await page.getByTestId("img-curve").scrollIntoViewIfNeeded();
  await page.waitForTimeout(500);
  await page.locator(".dialog.images").screenshot({ path: `${OUT}/image-curve.png` });
  await page.getByTestId("img-close").click();
  await page.getByTestId("tb-trace").click();
  await page.getByTestId("trc-threshold").fill("200");
  await page.waitForTimeout(1500);
  await page.locator(".dialog.trace").screenshot({ path: `${OUT}/trace.png` });
  await lang(page, "en");
  await page.waitForTimeout(500);
  await page.locator(".dialog.trace").screenshot({ path: `${OUT}/trace-en.png` });
  await page.getByTestId("trc-close").click();
  await lang(page, "pl");
  await run(page, "layer.set", { index: 1, speed: 100, power_max: 60 });
  await bc(page, (b) => b.exec("preview.open"));
  await page.getByTestId("preview-burn").check();
  await expect(page.getByTestId("preview-burn-info")).toContainText("J", { timeout: 20_000 });
  await page.waitForTimeout(500);
  await page.locator(".dialog.preview").screenshot({ path: `${OUT}/burn.png` });
});

test("screens_m4_text", async ({ page }) => {
  // lista tylko z fontami wbudowanymi i testowym: zrzut nie zależy od fontów komputera
  await run(page, "font.folders", { add: FONTS });
  await run(page, "font.mark", { family: "Hershey Script", favorite: true, categories: ["Szyldy"] });
  try {
    await page.getByTestId("fonts-btn").click();
    const dlg = page.locator(".dialog.fontmgr");
    await page.getByTestId("fnt-query").fill("hershey");
    await page.getByTestId("fnt-sample").fill("Zażółć gęślą jaźń 123");
    await page.getByTestId("fnt-row-Hershey Script").click();
    for (const f of ["Gothic", "Sans", "Script", "Serif"]) await expect(page.getByTestId(`fnt-row-Hershey ${f}`).locator("svg path")).toHaveAttribute("d", /^M/);
    // ścieżka folderu zawiera nazwę konta
    const hide = () => page.locator(".fnt-path").evaluateAll((l) => l.forEach((e) => (e.textContent = "D:\\Fonty")));
    await hide();
    await dlg.screenshot({ path: `${OUT}/fonts.png` });
    await lang(page, "en");
    await page.waitForTimeout(500);
    await hide();
    await dlg.screenshot({ path: `${OUT}/fonts-en.png` });
    await lang(page, "pl");
    await page.getByTestId("fnt-close").click();
  } finally {
    await run(page, "font.folders", { remove: FONTS });
    await run(page, "font.mark", { family: "Hershey Script", favorite: false, categories: [] });
  }
  // napis na okręgu, fala i pisanie na kanwie
  const c = await run<{ id: number }>(page, "shape.ellipse", { cx: 90, cy: 90, rx: 32, ry: 32 });
  const a = await run<{ id: number }>(page, "text.add", { text: "Pracownia Żółw - drewno i sklejka - ", font: "Hershey Serif", size: 6, path_id: c.id, offset: 3, flip: true });
  const b = await run<{ id: number }>(page, "text.add", { text: "Dzień dobry", x: 66, y: 86, font: "Hershey Script", size: 6 });
  await run(page, "text.warp", { id: b.id, preset: "arc", amount: 40 });
  await run(page, "selection.set", { ids: [a.id] });
  await bc(page, (b) => b.refresh());
  await page.getByTestId("text-btn").click();
  await page.waitForTimeout(900);
  await page.locator(".dialog.textdlg").screenshot({ path: `${OUT}/text.png` });
  await lang(page, "en");
  await page.waitForTimeout(900);
  await page.locator(".dialog.textdlg").screenshot({ path: `${OUT}/text-en.png` });
  await page.getByTestId("txt-close").click();
  await lang(page, "pl");
  await run(page, "selection.set", { ids: [a.id, b.id, c.id] });
  await bc(page, (b) => b.refresh());
  await bc(page, (b) => b.exec("view.zoom_selection"));
  await run(page, "selection.clear");
  await page.getByTestId("tool-text").click();
  const box = (await page.locator("#canvas").boundingBox())!;
  await page.mouse.click(box.x + box.width * 0.02, box.y + box.height * 0.95);
  await page.keyboard.type("Pisanie na kanwie");
  await page.keyboard.press("Shift+Control+ArrowLeft");
  await page.waitForTimeout(700);
  await page.locator("#canvas").screenshot({ path: `${OUT}/text-canvas.png` });
  await page.keyboard.press("Escape");
});

test("screens_m4_codes", async ({ page }) => {
  const dir = join(tmpdir(), `bc-shots-codes-${process.pid}`);
  mkdirSync(dir, { recursive: true });
  const csv = join(dir, "pracownicy.csv");
  writeFileSync(csv, "Imię;Dział\nŻaneta Wójcik;Biuro\nJan Kos;Hala\nEwa Lis;Magazyn\nAdam Zych;Hala\nOla Nowak;Biuro\nPiotr Bąk;Hala\n");
  await run(page, "data.field_set", { name: "nr", field: { kind: "serial", start: 101, digits: 5 } });
  await run(page, "data.field_set", { name: "data", field: { kind: "date", format: "%m.%Y" } });
  await run(page, "data.source_add", { path: csv });
  const r = await run<{ id: number }>(page, "shape.rect", { x: 10, y: 10, w: 80, h: 34, layer: 0 });
  const a = await run<{ id: number }>(page, "text.add", { text: "{Imię}\n{Dział}\nNr {nr}", x: 40, y: 34, size: 4, variable: true });
  const c = await run<{ id: number }>(page, "code.add", { symbology: "qr", data: "https://example.com/{nr}", variable: true, module: 0.8, x: 12, y: 15 });
  await run(page, "selection.set", { ids: [c.id] });
  await bc(page, (b) => b.refresh());
  await page.getByTestId("code-btn").click();
  await page.waitForTimeout(900);
  await page.locator(".dialog.codedlg").screenshot({ path: `${OUT}/code.png` });
  await lang(page, "en");
  await page.waitForTimeout(900);
  await page.locator(".dialog.codedlg").screenshot({ path: `${OUT}/code-en.png` });
  await page.getByTestId("code-close").click();
  await lang(page, "pl");
  await run(page, "selection.set", { ids: [r.id, a.id, c.id] });
  await bc(page, (b) => b.refresh());
  await page.getByTestId("data-btn").click();
  await page.waitForTimeout(500);
  await page.locator(".dialog.datadlg").screenshot({ path: `${OUT}/data.png` });
  await lang(page, "en");
  await page.waitForTimeout(500);
  await page.locator(".dialog.datadlg").screenshot({ path: `${OUT}/data-en.png` });
  await lang(page, "pl");
  await page.getByTestId("data-columns").fill("2");
  await page.getByTestId("data-merge").click();
  await expect(page.getByTestId("data-message")).toContainText("6");
  await page.getByTestId("data-close").click();
  await bc(page, (b) => b.exec("view.zoom_selection"));
  await run(page, "selection.clear");
  await page.waitForTimeout(700);
  await page.locator("#canvas").screenshot({ path: `${OUT}/data-sheet.png` });
});
