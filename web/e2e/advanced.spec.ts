// Obrazy zaawansowane (M4.3, ADR 0018): nowe tryby i korekty w oknie „Obraz”,
// kalibracja dwoma punktami, okno „Trasowanie”, bitmapa z zaznaczenia i symulacja
// wypalenia w oknie Podgląd.

import { expect, Page, test } from "@playwright/test";
import { existsSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { bc, objects, pickPath, resetDocument } from "./helpers";
import { png } from "./png";

const OUT = "test-results";
const DIR = join(tmpdir(), `bc-e2e-advanced-${process.pid}`);

const run = <T = any>(page: Page, id: string, params: unknown = {}) => bc<T>(page, `(b) => b.rpc.execute(${JSON.stringify(id)}, ${JSON.stringify(params)})`);
const settings = (page: Page) => bc<any>(page, async (b) => (await b.rpc.execute("image.info", { id: b.scene.objects[0].id })).settings);

async function lang(page: Page, l: string) {
  await bc(page, `async (b) => { await b.rpc.execute("prefs.set", { key: "ui.lang", value: "${l}" }); await b.loadPrefs(); }`);
}

/** 200 × 100 px, 254 DPI (20 × 10 mm): czarne koło r = 30 px na jasnym gradiencie. */
function picture(name = "kolo.png") {
  mkdirSync(DIR, { recursive: true });
  const p = join(DIR, name);
  writeFileSync(p, png(200, 100, (x, y) => (Math.hypot(x - 100, y - 50) < 30 ? 10 : 180 + Math.round(x / 4)), 254));
  return p;
}

async function place(page: Page) {
  await run(page, "image.place", { path: picture(), x: 50, y: 50, width: 200 });
  await expect.poll(() => objects(page)).toBe(1);
}

async function fill(page: Page, id: string, v: string) {
  await page.getByTestId(id).fill(v);
  await page.getByTestId(id).press("Enter");
}

/** Kontrolki okna bez polecenia w rejestrze albo bez opisu (REQ-01-029). */
const untitled = (page: Page, dialog: string) => bc<string[]>(page, `(b) => [...document.querySelectorAll('[data-testid="${dialog}"] :is(button, input, select, svg[data-command])')]
  .filter((e) => !b.commands.has(e.dataset.command ?? "") || !(e.getAttribute("title") ?? "").trim() || (e.getAttribute("title") ?? "").includes(".title"))
  .map((e) => e.dataset.testid + " " + e.dataset.command)`);

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => localStorage.clear());
  await resetDocument(page);
  await lang(page, "pl");
});

test.afterAll(() => rmSync(DIR, { recursive: true, force: true }));

test("req_06_010_new_modes_and_corrections", async ({ page }) => {
  await place(page);
  await page.getByTestId("tb-images").click();
  await expect(page.getByTestId("img-grid")).toContainText("×");
  await page.getByTestId("img-mode").selectOption("halftone");
  await fill(page, "img-halftone-lpi", "20");
  await fill(page, "img-halftone-angle", "30");
  await page.getByTestId("img-halftone-shape").selectOption("line");
  await expect.poll(async () => (await settings(page)).halftone).toEqual({ lpi: 20, angle: 30, shape: "line" });
  await page.getByTestId("img-mode").selectOption("pulse");
  await fill(page, "img-pulse-min", "0,3");
  await expect.poll(async () => (await settings(page)).pulse.min).toBe(0.3);
  await page.getByTestId("img-mode").selectOption("sketch");
  await fill(page, "img-sketch-strength", "5");
  await expect.poll(async () => (await settings(page)).sketch.strength).toBe(5);
  await fill(page, "img-sharpen", "150");
  await fill(page, "img-sharpen_radius", "3");
  await page.getByTestId("img-equalize").check();
  await fill(page, "img-black_point", "20");
  await fill(page, "img-white_point", "230");
  // seria edycji z podglądem ditheru po każdej: na obciążonej maszynie trwa kilka sekund
  await expect.poll(() => settings(page), { timeout: 20_000 }).toMatchObject({ sharpen: 150, sharpen_radius: 3, equalize: true, black_point: 20, white_point: 230 });
  expect(await untitled(page, "img-dialog")).toEqual([]);
  await page.screenshot({ path: `${OUT}/advanced-dialog.png` });
});

test("req_06_023_req_06_022_curve_editor", async ({ page }) => {
  await place(page);
  await page.getByTestId("tb-images").click();
  const c = page.getByTestId("img-curve");
  await c.scrollIntoViewIfNeeded();
  const box = (await c.boundingBox())!;
  // klik dodaje punkt: połowa zakresu, wyżej niż prosta
  await page.mouse.click(box.x + box.width / 2, box.y + box.height / 4);
  await expect.poll(async () => (await settings(page)).curve?.length ?? 0).toBe(3);
  const [, mid] = (await settings(page)).curve;
  expect(Math.abs(mid[0] - 127.5)).toBeLessThan(4);
  expect(Math.abs(mid[1] - 191)).toBeLessThan(4);
  // przeciągnięcie przesuwa punkt
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 4);
  await page.mouse.down();
  await page.mouse.move(box.x + box.width / 2, box.y + (box.height * 3) / 4, { steps: 4 });
  await page.mouse.up();
  await expect.poll(async () => (await settings(page)).curve[1][1]).toBeLessThan(70);
  await page.screenshot({ path: `${OUT}/advanced-curve.png` });
  await page.getByTestId("img-curve-reset").click();
  await expect.poll(async () => (await settings(page)).curve ?? []).toEqual([]);
  // krzywa mocy tylko w Skali szarości
  await expect(page.getByTestId("img-power_curve")).toHaveCount(0);
  await page.getByTestId("img-mode").selectOption("grayscale");
  await expect(page.getByTestId("img-power_curve")).toBeVisible();
});

test("req_06_032_calibrate_with_two_clicks", async ({ page }) => {
  await place(page);
  await page.getByTestId("tb-images").click();
  await expect(page.getByTestId("img-grid")).toContainText("×");
  await page.getByTestId("img-cal-pick").click();
  const box = (await page.getByTestId("img-canvas").boundingBox())!;
  // punkty w 1/4 i 3/4 szerokości obrazu, który ma 200 mm
  await expect(page.getByTestId("img-cal-info")).toContainText("1");
  await expect.poll(() => bc<number>(page, (b) => b.images.shown.size[0])).toBeLessThan(400);
  const w = (await bc<number>(page, (b) => b.images.shown.size[0])) * (box.width / 512);
  await page.mouse.click(box.x + w / 4, box.y + 40);
  await page.mouse.click(box.x + (w * 3) / 4, box.y + 40);
  await expect(page.getByTestId("img-cal-info")).toContainText(/100|99,|100,/);
  await fill(page, "img-cal-distance", "50");
  await page.screenshot({ path: `${OUT}/advanced-calibrate.png` });
  await page.getByTestId("img-cal-apply").click();
  const width = () => bc<number>(page, (b) => { const [x0, , x1] = b.scene.objects[0].bbox; return x1 - x0; });
  await expect.poll(async () => Math.abs((await width()) - 100)).toBeLessThan(1.5);
});

test("req_06_033_trace_dialog", async ({ page }) => {
  await place(page);
  await page.getByTestId("tb-trace").click();
  await expect(page.getByTestId("trc-dialog")).toBeVisible();
  await expect(page.getByTestId("trc-info")).toContainText("1");
  expect(await untitled(page, "trc-dialog")).toEqual([]);
  await fill(page, "trc-ignore", "30");
  await fill(page, "trc-threshold", "100");
  await expect(page.getByTestId("trc-info")).toContainText("1");
  await page.screenshot({ path: `${OUT}/advanced-trace.png` });
  await page.getByTestId("trc-run").click();
  await expect.poll(() => objects(page)).toBe(2);
  const [x0, y0, x1, y1] = await bc<number[]>(page, (b) => b.scene.objects.find((o: any) => o.type !== "image").bbox);
  for (const [a, b] of [[x0, 120], [y0, 70], [x1, 180], [y1, 130]]) expect(Math.abs(a - b)).toBeLessThan(1.5);
});

test("req_06_039_batch_trace_files", async ({ page }) => {
  await place(page);
  await page.getByTestId("tb-trace").click();
  await page.getByTestId("trc-files").click();
  await pickPath(page, picture("drugi.png"));
  await expect(page.getByTestId("trc-file-list")).toContainText("drugi.png");
  await page.getByTestId("trc-files").click();
  await pickPath(page, picture("trzeci.png"));
  await page.getByTestId("trc-run-files").click();
  await expect(page.getByTestId("trc-message")).toContainText("2");
  expect(existsSync(join(DIR, "drugi.svg")) && existsSync(join(DIR, "trzeci.svg"))).toBe(true);
});

test("req_06_040_selection_to_bitmap", async ({ page }) => {
  await run(page, "shape.rect", { x: 50, y: 50, w: 40, h: 20, layer: 2 });
  await run(page, "selection.all");
  await expect.poll(() => bc(page, (b) => b.scene.selection.length)).toBe(1);
  await page.getByTestId("tb-images").click();
  await page.getByTestId("img-bitmap-dpi").fill("200");
  await page.getByTestId("img-bitmap-make").click();
  await expect.poll(() => bc(page, (b) => b.scene.objects.map((o: any) => o.type))).toEqual(["image"]);
});

test("req_09_007_burn_simulation_in_preview", async ({ page }) => {
  await run(page, "shape.rect", { x: 50, y: 50, w: 40, h: 20, layer: 2 });
  await page.getByTestId("tb-preview").click();
  await page.getByTestId("preview-burn").check();
  await expect(page.getByTestId("preview-burn-note")).toContainText("rzybliżenie");
  await expect(page.getByTestId("preview-burn-info")).toContainText("J");
  await expect.poll(() => bc(page, (b) => b.preview.stats.burn)).toBe(1);
  const energy = () => bc<number>(page, (b) => b.preview.burn.energy);
  const before = await energy();
  await fill(page, "preview-watts", "20");
  await expect.poll(async () => Math.round(((await energy()) / before) * 100)).toBe(200);
  expect(await untitled(page, "preview-dialog")).toEqual([]);
  await page.screenshot({ path: `${OUT}/advanced-burn.png` });
});

test("req_01_003_advanced_windows_in_english", async ({ page }) => {
  await lang(page, "en");
  await place(page);
  for (const [btn, dlg, close] of [["tb-images", "img-dialog", "img-close"], ["tb-trace", "trc-dialog", "trc-close"]]) {
    await page.getByTestId(btn).click();
    const text = await page.getByTestId(dlg).innerText();
    expect(text).not.toMatch(/[ąćęłńóśźż]|\b(img|trc)-/i);
    await page.getByTestId(close).click();
    if (dlg !== "trc-dialog") continue;
    // zmiana języka przy otwartym oknie zmienia też wynik podglądu
    await page.getByTestId(btn).click();
    await expect(page.getByTestId("trc-info")).toContainText("Contours");
    await lang(page, "pl");
    await expect(page.getByTestId("trc-info")).toContainText("Kontury");
    await page.getByTestId(close).click();
  }
});
