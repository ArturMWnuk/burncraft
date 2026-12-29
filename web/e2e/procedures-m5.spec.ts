// Zrzuty ekranu do procedur ręcznych M5 (docs/procedures/M5-gui-checks.md): okno Kamera
// i nakładka. Obraz „kamery” jest rysowany w teście. Tylko na żądanie:
// BC_SCREENSHOTS=1 npx playwright test procedures-m5

import { expect, Page, test } from "@playwright/test";
import { mkdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { bc, resetDocument } from "./helpers";
import { photo, Pose } from "./sheet";

const OUT = "../docs/procedures/img/m5";
const DIR = join(tmpdir(), "bc-shots-camera");
const LID: Pose = { size: [1600, 1200], f: 1150, at: [205, 195], z: 490, tilt: [6, -4, 2] };
const SIDE: Pose = { size: [1600, 1200], f: 1000, at: [200, 150], z: 520, tilt: [-32, 0, 0] };

test.skip(!process.env.BC_SCREENSHOTS, "zrzuty do procedur: BC_SCREENSHOTS=1");
test.setTimeout(120_000);
test.use({ viewport: { width: 1280, height: 860 } });

const run = <T = any>(page: Page, id: string, params: unknown = {}) => bc<T>(page, `(b) => b.rpc.execute(${JSON.stringify(id)}, ${JSON.stringify(params)})`);

async function lang(page: Page, l: string) {
  await bc(page, `async (b) => { await b.rpc.execute("prefs.set", { key: "ui.lang", value: "${l}" }); await b.loadPrefs(); }`);
}

async function show(page: Page, name: string, data: Buffer) {
  const path = join(DIR, `${name}.png`);
  writeFileSync(path, data);
  if (!(await run(page, "camera.list")).cameras.some((c: any) => c.name === name)) await run(page, "camera.save", { name, source: { kind: "file", path } });
}

async function shot(page: Page, name: string) {
  await page.waitForTimeout(900);
  await page.locator(".dialog.camera").screenshot({ path: `${OUT}/${name}.png` });
}

test("screens_m5_camera", async ({ page }) => {
  mkdirSync(DIR, { recursive: true });
  await page.addInitScript(() => localStorage.clear());
  await resetDocument(page);
  await lang(page, "pl");
  const refresh = () => bc(page, (b) => b.refresh());

  // kalibracja obiektywu
  await run(page, "camera.pattern", { kind: "chessboard" });
  await refresh();
  const views: [number, number, number, [number, number]][] = [[20, 0, 0, [100, 70]], [-22, 10, 5, [40, 30]], [5, 25, -8, [160, 110]], [-8, -26, 90, [100, 70]], [24, 18, 0, [150, 30]], [-18, -20, 0, [50, 110]]];
  for (const [rx, ry, rz, at] of views) {
    await show(page, "Pokrywa", await photo(page, { size: [1600, 1200], f: 1150, at, z: 250, tilt: [rx, ry, rz] }));
    await run(page, "camera.calibrate_add", { kind: "chessboard" });
  }
  await page.getByTestId("camera-btn").click();
  await page.getByTestId("cam-tab-lens").click();
  await page.getByTestId("cam-view-add").click();
  await expect(page.getByTestId("cam-message")).toContainText("Zdjęć: 7");
  await page.getByTestId("cam-solve").click();
  await expect(page.getByTestId("cam-quality")).toBeVisible();
  await shot(page, "lens");
  await page.getByTestId("cam-close").click();

  // wyrównanie arkuszem
  await run(page, "document.new");
  await run(page, "camera.pattern_bed");
  await refresh();
  await page.locator("#canvas").screenshot({ path: `${OUT}/sheet.png` });
  await show(page, "Pokrywa", await photo(page, LID));
  await page.getByTestId("camera-btn").click();
  await page.getByTestId("cam-tab-align").click();
  await page.getByTestId("cam-photo").click();
  const img = page.locator("img[data-testid=cam-photo]");
  await expect(img).toBeVisible();
  for (const [x, y] of [[0.2, 0.2], [0.5, 0.2], [0.8, 0.2]]) {
    const b = await img.evaluate((e) => [e.clientWidth, e.clientHeight]);
    await img.click({ position: { x: b[0] * x, y: b[1] * y } });
  }
  await shot(page, "align-clicks");
  await page.getByTestId("cam-photo-cancel").click();
  await page.getByTestId("cam-align-auto").click();
  await expect(page.getByTestId("cam-alignment")).toBeVisible();
  await shot(page, "align");
  await page.getByTestId("cam-close").click();

  // druga kamera, mozaika
  await show(page, "Bok", await photo(page, SIDE));
  await page.getByTestId("camera-btn").click();
  await page.getByTestId("cam-mosaic").click();
  await expect(page.getByTestId("cam-live-Bok")).toBeVisible();
  await shot(page, "mosaic");
  await page.getByTestId("cam-close").click();

  // próbna kamera USB: regulacje i presety
  writeFileSync(`${test.info().project.outputDir}/fake-camera.png`, await photo(page, LID));
  await page.getByTestId("camera-btn").click();
  await page.getByTestId("cam-new").click();
  await page.getByTestId("cam-name").fill("USB");
  await expect(page.getByTestId("cam-device")).toContainText("Kamera próbna");
  await shot(page, "source");
  await page.getByTestId("cam-save").click();
  await page.getByTestId("cam-tab-picture").click();
  await page.getByTestId("cam-preset").fill("Lampa włączona");
  await page.getByTestId("cam-preset-save").click();
  await expect(page.getByTestId("cam-preset-apply-0")).toBeVisible();
  await shot(page, "picture");
  await lang(page, "en");
  await shot(page, "picture-en");
  await lang(page, "pl");
  await page.getByTestId("cam-close").click();

  // nakładka pod nowym projektem
  await run(page, "camera.remove", { name: "USB" });
  await run(page, "document.new");
  await run(page, "shape.ellipse", { cx: 200, cy: 290, rx: 45, ry: 30, layer: 1 });
  await refresh();
  await page.getByTestId("camera-btn").click();
  await page.getByTestId("cam-pick-Pokrywa").click();
  await page.getByTestId("cam-tab-overlay").click();
  await page.getByTestId("cam-overlay-update").click();
  await expect(page.getByTestId("cam-message")).toContainText("pod projektem");
  await shot(page, "overlay");
  await page.getByTestId("cam-close").click();
  await page.waitForTimeout(500);
  await page.screenshot({ path: `${OUT}/overlay-canvas.png` });

  for (const c of (await run(page, "camera.list")).cameras) await run(page, "camera.remove", { name: c.name });
  await run(page, "camera.overlay_clear");
  rmSync(DIR, { recursive: true, force: true });
});
