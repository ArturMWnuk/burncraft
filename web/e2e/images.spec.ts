// Obrazy (M4.2, ADR 0017): import, wyświetlanie kafelkami, okno „Obraz” z podglądem
// ditheru 1:1, przycięcie, maska i eksport. Każda kontrolka to polecenie rejestru.

import { expect, Page, test } from "@playwright/test";
import { mkdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { bc, clickWorld, objects, pickPath, resetDocument, screenOf } from "./helpers";
import { png } from "./png";

const OUT = "test-results";
const DIR = join(tmpdir(), `bc-e2e-images-${process.pid}`);

async function lang(page: Page, l: string) {
  await bc(page, `async (b) => { await b.rpc.execute("prefs.set", { key: "ui.lang", value: "${l}" }); await b.loadPrefs(); }`);
}

const run = <T = any>(page: Page, id: string, params: unknown = {}) => bc<T>(page, `(b) => b.rpc.execute(${JSON.stringify(id)}, ${JSON.stringify(params)})`);

/** Gradient 200 × 100 px, 254 DPI (20 × 10 mm): lewa strona czarna. */
function gradient(name = "gradient.png") {
  mkdirSync(DIR, { recursive: true });
  const p = join(DIR, name);
  writeFileSync(p, png(200, 100, (x) => Math.round((x * 255) / 199), 254));
  return p;
}

const settings = (page: Page) => bc<any>(page, async (b) => (await b.rpc.execute("image.info", { id: b.scene.objects[0].id })).settings);

/** Średnia jasność kwadratu 5 × 5 px okna wokół punktu świata. */
async function lum(page: Page, x: number, y: number) {
  const [sx, sy] = await screenOf(page, x, y);
  const shot = await page.screenshot({ clip: { x: Math.round(sx) - 2, y: Math.round(sy) - 2, width: 5, height: 5 } });
  return page.evaluate(async (b64) => {
    const img = await createImageBitmap(await (await fetch(`data:image/png;base64,${b64}`)).blob());
    const c = new OffscreenCanvas(5, 5).getContext("2d")!;
    c.drawImage(img, 0, 0);
    const d = c.getImageData(0, 0, 5, 5).data;
    let s = 0;
    for (let i = 0; i < d.length; i += 4) s += (d[i] + d[i + 1] + d[i + 2]) / 3;
    return s / 25;
  }, shot.toString("base64"));
}

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => localStorage.clear());
  await resetDocument(page);
  await lang(page, "pl");
  await bc(page, (b) => (b.commandLog = []));
});

test.afterEach(async ({ page }) => lang(page, "pl"));

async function place(page: Page) {
  await run(page, "image.place", { path: gradient(), x: 50, y: 50, width: 200 });
  await expect.poll(() => objects(page)).toBe(1);
  await bc(page, (b) => b.zoomPage());
}

async function openDialog(page: Page) {
  await page.getByTestId("tb-images").click();
  await expect(page.getByTestId("img-dialog")).toBeVisible();
  await expect(page.getByTestId("img-grid")).toContainText("×");
}

test("req_02_096_import_image_and_show_on_canvas", async ({ page }) => {
  await page.getByTestId("tb-file.import").click();
  await pickPath(page, gradient());
  await expect.poll(() => objects(page)).toBe(1);
  await run(page, "edit.undo");
  await place(page);
  // obraz 200 × 100 mm w (50, 50): lewa strona ciemna, prawa jasna
  await expect.poll(() => lum(page, 60, 100)).toBeLessThan(60);
  expect(await lum(page, 240, 100)).toBeGreaterThan(200);
  // negatyw, lustro i maska od razu na obszarze roboczym
  const id = await bc<number>(page, (b) => b.scene.objects[0].id);
  await run(page, "image.set", { ids: [id], settings: { negative: true } });
  await expect.poll(() => lum(page, 60, 100)).toBeGreaterThan(200);
  await run(page, "image.set", { ids: [id], settings: { mirror_x: true } });
  await expect.poll(() => lum(page, 60, 100)).toBeLessThan(60);
  await page.screenshot({ path: `${OUT}/images-canvas.png` });
  // klik w środek obrazu zaznacza go
  await run(page, "selection.clear");
  await expect.poll(() => bc(page, (b) => b.scene.selection.length)).toBe(0);
  await clickWorld(page, 150, 100);
  await expect.poll(() => bc(page, (b) => b.scene.selection)).toEqual([id]);
});

test("req_06_042_image_dialog_settings_and_preview", async ({ page }) => {
  await place(page);
  const btn = page.getByTestId("tb-images");
  await expect(btn).toHaveAttribute("data-command", "images.open");
  await openDialog(page);
  const dlg = page.getByTestId("img-dialog");
  await expect(dlg.locator("h2")).toHaveText("Obraz");
  await expect(page.getByTestId("img-info")).toContainText("200 × 100 px");
  const bad = await bc<string[]>(page, `(b) => [...document.querySelectorAll('[data-testid="img-dialog"] :is(button, input, select)')]
    .filter((e) => !b.commands.has(e.dataset.command ?? "") || !e.title.trim() || e.title.includes(".title"))
    .map((e) => e.dataset.testid + " " + e.dataset.command + " " + e.title)`);
  expect(bad).toEqual([]);
  // podgląd ma tylko czerń i biel przy ditherze
  const levels = () => bc<number>(page, (b) => b.images.previewLevels());
  await page.getByTestId("img-spot").fill("0");
  await page.getByTestId("img-spot").press("Enter");
  await expect.poll(levels).toBe(2);
  await page.getByTestId("img-mode").selectOption("grayscale");
  await expect.poll(async () => (await settings(page)).mode).toBe("grayscale");
  await expect.poll(levels).toBeGreaterThan(20);
  await page.getByTestId("img-mode").selectOption("stucki");
  await page.getByTestId("img-gamma").fill("1,8");
  await page.getByTestId("img-gamma").press("Enter");
  await page.getByTestId("img-brightness").fill("10");
  await page.getByTestId("img-brightness").press("Enter");
  await page.getByTestId("img-negative").check();
  await expect.poll(() => settings(page)).toMatchObject({ mode: "stucki", gamma: 1.8, brightness: 10, negative: true });
  // DPI zmienia siatkę lasera: 200 mm przy 254 DPI = 2000 kropek
  await page.getByTestId("img-dpi").fill("254");
  await page.getByTestId("img-dpi").press("Enter");
  await expect(page.getByTestId("img-grid")).toContainText("2000 × 1000");
  // zła wartość zostaje w oknie z komunikatem
  await page.getByTestId("img-gamma").fill("0");
  await page.getByTestId("img-gamma").press("Enter");
  await expect(page.getByTestId("img-error")).toContainText("amma");
  expect((await settings(page)).gamma).toBe(1.8);
  // pass-through wyłącza pola, które nie mają wtedy znaczenia
  await page.getByTestId("img-pass_through").check();
  await expect(page.getByTestId("img-mode")).toBeDisabled();
  await expect(page.getByTestId("img-grid")).toContainText("200 × 100");
  await page.screenshot({ path: `${OUT}/images-dialog.png` });
});

test("req_06_029_req_06_041_crop_mask_export", async ({ page }) => {
  await place(page);
  await openDialog(page);
  for (const [k, v] of [["x", "100"], ["y", "0"], ["w", "100"], ["h", "50"]]) await page.getByTestId(`img-crop-${k}`).fill(v);
  await page.getByTestId("img-crop-apply").click();
  await expect.poll(async () => (await settings(page)).crop).toEqual([100, 0, 100, 50]);
  await page.getByTestId("img-crop-reset").click();
  await expect.poll(async () => (await settings(page)).crop ?? null).toBeNull();
  // maska: zaznaczony kształt razem z obrazem
  const img = await bc<number>(page, (b) => b.scene.objects[0].id);
  const r = await run(page, "shape.ellipse", { cx: 150, cy: 100, rx: 40, ry: 40, layer: 2 });
  await run(page, "selection.set", { ids: [img, r.id] });
  await expect(page.getByTestId("img-mask-set")).toBeEnabled();
  await page.getByTestId("img-mask-set").click();
  await expect.poll(() => objects(page)).toBe(1);
  await bc(page, (b) => b.zoomPage());
  await page.screenshot({ path: `${OUT}/images-mask.png` });
  await page.getByTestId("img-export").click();
  const out = join(DIR, "wynik.png");
  await pickPath(page, out);
  await expect(page.getByTestId("img-message")).toContainText("wynik.png");
  await page.getByTestId("img-mask-clear").click();
  await expect.poll(() => objects(page)).toBe(2);
});

test("req_01_003_images_dialog_in_english", async ({ page }) => {
  await lang(page, "en");
  await place(page);
  await openDialog(page);
  await expect(page.getByTestId("img-dialog").locator("h2")).toHaveText("Image");
  const text = await page.getByTestId("img-dialog").innerText();
  expect(text).not.toMatch(/[ąćęłńóśźż]|images-/i);
});