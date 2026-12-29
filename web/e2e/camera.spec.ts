// M5.1 (ADR 0022): okno „Kamera” i nakładka z obrazem stołu. Kamerą jest plik ze zdjęciem
// narysowanym w teście albo próbna kamera USB (BURNCRAFT_FAKE_CAMERA).

import { expect, Page, test } from "@playwright/test";
import { existsSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { bc, objects, pickPath, resetDocument, screenOf } from "./helpers";
import { png } from "./png";
import { photo, Pose, project } from "./sheet";

const DIR = join(tmpdir(), `bc-e2e-camera-${process.pid}`);
const POSE: Pose = { size: [1600, 1500], f: 1500, at: [205, 195], z: 480, tilt: [6, -4, 3] };

const run = <T = any>(page: Page, id: string, params: unknown = {}) => bc<T>(page, `(b) => b.rpc.execute(${JSON.stringify(id)}, ${JSON.stringify(params)})`);

async function lang(page: Page, l: string) {
  await bc(page, `async (b) => { await b.rpc.execute("prefs.set", { key: "ui.lang", value: "${l}" }); await b.loadPrefs(); }`);
}

const untitled = (page: Page) => bc<string[]>(page, `(b) => [...document.querySelectorAll('[data-testid="cam-dialog"] :is(button, input, select, textarea)')]
  .filter((e) => !b.commands.has(e.dataset.command ?? "") || !(e.getAttribute("title") ?? "").trim() || (e.getAttribute("title") ?? "").includes(".title"))
  .map((e) => e.dataset.testid + " " + e.dataset.command)`);

async function clean(page: Page) {
  await bc(page, async (b) => {
    for (const c of (await b.rpc.execute("camera.list", {})).cameras) await b.rpc.execute("camera.remove", { name: c.name });
    await b.rpc.execute("camera.overlay_clear", {});
    await b.rpc.execute("camera.overlay_set", { visible: true, opacity: 1, blur: 0 });
  });
}

/** Kamera plikowa z danym obrazem. */
async function fileCamera(page: Page, name: string, data: Buffer) {
  const path = join(DIR, `${name}.png`);
  writeFileSync(path, data);
  const known = (await run(page, "camera.list")).cameras.some((c: any) => c.name === name);
  if (!known) await run(page, "camera.save", { name, source: { kind: "file", path } });
  return path;
}

/** Jasność piksela kanwy w punkcie stołu (mm), po dorysowaniu nakładki. */
async function pixel(page: Page, x: number, y: number): Promise<number> {
  const [sx, sy] = await screenOf(page, x, y);
  return page.evaluate(([sx, sy]) => {
    const b = (window as any).burncraft;
    b.paint();
    const c = document.getElementById("canvas") as HTMLCanvasElement;
    const r = c.getBoundingClientRect();
    const k = c.width / r.width;
    const gl = c.getContext("webgl2")!;
    const px = new Uint8Array(4);
    gl.readPixels(Math.round((sx - r.left) * k), Math.round((r.bottom - sy) * k), 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, px);
    return px[0];
  }, [sx, sy] as const);
}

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

test("req_03_045_req_12_022_camera_window", async ({ page }) => {
  const path = join(DIR, "góra.png");
  writeFileSync(path, png(640, 480, (x) => (x < 320 ? 60 : 200)));
  await page.getByTestId("camera-btn").click();
  await expect(page.getByTestId("cam-dialog")).toBeVisible();
  await page.getByTestId("cam-name").fill("Góra");
  await page.getByTestId("cam-kind").selectOption("file");
  await page.getByTestId("cam-path").fill(path);
  expect(await untitled(page)).toEqual([]);
  await page.getByTestId("cam-save").click();
  await expect(page.getByTestId("cam-message")).toHaveText("Zapisano: Góra.");
  const live = page.getByTestId("cam-live-Góra");
  await expect(live).toBeVisible();
  await expect.poll(() => live.evaluate((e: HTMLImageElement) => e.naturalWidth)).toBe(640);
  // podgląd jest na żywo
  writeFileSync(path, png(320, 240, () => 100));
  await expect.poll(() => live.evaluate((e: HTMLImageElement) => e.naturalWidth)).toBe(320);
  for (const tab of ["picture", "lens", "align", "overlay", "source"]) {
    await page.getByTestId(`cam-tab-${tab}`).click();
    await expect(page.getByTestId(`cam-tab-${tab}`)).toHaveAttribute("aria-selected", "true");
    expect(await untitled(page), tab).toEqual([]);
  }
  await page.getByTestId("cam-tab-picture").click();
  await expect(page.getByTestId("cam-no-controls")).toBeVisible();
  await page.getByTestId("cam-shot-raw").click();
  const out = join(DIR, "zdjecie.png");
  await pickPath(page, out);
  await expect(page.getByTestId("cam-message")).toContainText("320 × 240");
  expect(existsSync(out)).toBe(true);
  await expect(page.getByTestId("cam-shot-flat")).toBeDisabled();
  // REQ-12-011: druga kamera i mozaika
  await fileCamera(page, "Bok", png(64, 64, () => 50));
  await page.getByTestId("cam-close").click();
  await expect(page.getByTestId("cam-dialog")).toBeHidden();
  await page.getByTestId("camera-btn").click();
  await page.getByTestId("cam-mosaic").click();
  await expect(page.getByTestId("cam-live-Bok")).toBeVisible();
  await expect(page.getByTestId("cam-live-Góra")).toBeVisible();
  // błąd źródła jest w miejscu obrazu
  rmSync(path);
  await page.getByTestId("cam-pick-Góra").click();
  await expect(page.getByTestId("cam-mosaic").and(page.locator("div"))).toHaveCount(0);
  await expect(page.locator(".cam-note")).toContainText("góra.png");
  await page.getByTestId("cam-tab-source").click();
  await page.getByTestId("cam-remove").click();
  await page.getByTestId("confirm-yes").click();
  await expect(page.getByTestId("cam-pick-Góra")).toHaveCount(0);
  await lang(page, "en");
  await expect(page.locator(".dialog.camera h2")).toHaveText("Camera");
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("cam-dialog")).toBeHidden();
});

test("req_12_016_req_03_005_auto_alignment_and_overlay_on_canvas", async ({ page }) => {
  await fileCamera(page, "Pokrywa", png(64, 64, () => 128));
  await page.getByTestId("camera-btn").click();
  await page.getByTestId("cam-tab-align").click();
  await page.getByTestId("cam-sheet").click();
  // okno zamyka się i widać arkusz: 9 krzyżyków i 5 znaczników
  await expect(page.getByTestId("cam-dialog")).toBeHidden();
  await expect.poll(() => objects(page)).toBe(14);
  await fileCamera(page, "Pokrywa", await photo(page, POSE));
  const marker = (await run(page, "camera.list")).targets.markers[2].corners;
  await run(page, "document.new");
  await bc(page, (b) => b.refresh());
  await page.getByTestId("camera-btn").click();
  await page.getByTestId("cam-tab-align").click();
  await page.getByTestId("cam-align-auto").click();
  await expect(page.getByTestId("cam-alignment")).toContainText("Wyrównana znacznikami");
  const max = (await run(page, "camera.list")).cameras[0].alignment.max;
  expect(max).toBeLessThan(0.5);
  await page.getByTestId("cam-tab-overlay").click();
  await page.getByTestId("cam-overlay-update").click();
  await expect(page.getByTestId("cam-message")).toHaveText("Obraz stołu jest pod projektem.");
  await page.getByTestId("cam-close").click();
  // brzeg znacznika na kanwie jest tam, gdzie był w projekcie: ciemno w środku, jasno obok
  const [x, y] = marker[3];
  await expect.poll(() => pixel(page, x - 1.5, y + 11)).toBeGreaterThan(150);
  expect(await pixel(page, x + 1.5, y + 11)).toBeLessThan(90);
  // krycie i widoczność z okna
  await page.getByTestId("camera-btn").click();
  await page.getByTestId("cam-tab-overlay").click();
  await page.getByTestId("cam-opacity").fill("0.5");
  await expect.poll(async () => (await run(page, "camera.list")).overlay.opacity).toBe(0.5);
  await expect.poll(() => pixel(page, x - 1.5, y + 11)).toBeLessThan(150);
  await page.getByTestId("cam-visible").uncheck();
  await expect.poll(() => pixel(page, x - 1.5, y + 11)).toBeLessThan(80);
  await page.getByTestId("cam-close").click();
  // przycisk na pasku odświeża obraz bez okna
  const before = await bc<number>(page, (b) => b.scene.camera_overlay.version);
  await page.getByTestId("tb-camera.overlay_update").click();
  await expect.poll(() => bc<number>(page, (b) => b.scene.camera_overlay.version)).toBeGreaterThan(before);
});

test("req_12_015_alignment_by_clicking_crosses", async ({ page }) => {
  await run(page, "camera.pattern_bed", {});
  await bc(page, (b) => b.refresh());
  await fileCamera(page, "Pokrywa", await photo(page, POSE));
  const marks: [number, number][] = (await run(page, "camera.list")).targets.marks;
  await page.getByTestId("camera-btn").click();
  await page.getByTestId("cam-tab-align").click();
  await page.getByTestId("cam-photo").click();
  const img = page.locator("img[data-testid=cam-photo]");
  await expect(img).toBeVisible();
  await page.getByTestId("cam-zoom").selectOption("2");
  await expect(page.getByTestId("cam-align")).toBeDisabled();
  expect(await untitled(page)).toEqual([]);
  for (const [i, [x, y]] of marks.entries()) {
    await expect(page.getByTestId("cam-next")).toContainText(`krzyżyk ${i + 1}:`);
    const [px, py] = project(POSE, x, y);
    const w = await img.evaluate((e) => [e.clientWidth, e.clientHeight]);
    await img.click({ position: { x: (px / POSE.size[0]) * w[0], y: (py / POSE.size[1]) * w[1] } });
  }
  await page.getByTestId("cam-align").click();
  await expect(page.getByTestId("cam-alignment")).toContainText("Wyrównana punktami");
  const a = (await run(page, "camera.list")).cameras[0].alignment;
  expect(a.points).toBe(9);
  expect(a.max).toBeLessThan(0.6);
  // błąd jest w mm, z przecinkiem w polskim interfejsie
  await expect(page.getByTestId("cam-message")).toContainText(/największy \d(,\d+)? mm/);
});

test("req_12_012_lens_calibration_in_window", async ({ page }) => {
  await fileCamera(page, "Pokrywa", png(64, 64, () => 128));
  await page.getByTestId("camera-btn").click();
  await page.getByTestId("cam-tab-lens").click();
  await page.getByTestId("cam-cols").fill("9");
  await page.getByTestId("cam-rows").fill("6");
  await page.getByTestId("cam-pattern-draw").click();
  await expect.poll(() => objects(page)).toBe(1);
  const shots: [number, number, number, [number, number]][] = [[20, 0, 0, [90, 60]], [-20, 10, 5, [60, 40]], [5, 25, -8, [120, 80]], [-8, -24, 90, [90, 60]], [24, 18, 0, [120, 40]]];
  await page.getByTestId("camera-btn").click();
  await page.getByTestId("cam-tab-lens").click();
  await page.getByTestId("cam-cols").fill("9");
  await page.getByTestId("cam-rows").fill("6");
  await expect(page.getByTestId("cam-solve")).toBeDisabled();
  for (const [i, [rx, ry, rz, at]] of shots.entries()) {
    await fileCamera(page, "Pokrywa", await photo(page, { size: [1280, 960], f: 1200, at, z: 260, tilt: [rx, ry, rz] }));
    await page.getByTestId("cam-view-add").click();
    await expect(page.getByTestId("cam-message")).toHaveText(`Rozpoznano 40 punktów. Zdjęć: ${i + 1}.`);
  }
  await expect(page.locator(".cam-dot")).toHaveCount(40);
  await page.getByTestId("cam-solve").click();
  await expect(page.getByTestId("cam-quality")).toContainText("pokrycie kadru");
  const lens = (await run(page, "camera.list")).cameras[0].lens;
  expect(Math.abs(lens.f[0] / 1200 - 1)).toBeLessThan(0.03);
  expect(await untitled(page)).toEqual([]);
  await page.getByTestId("cam-tab-picture").click();
  await page.getByTestId("cam-flat").check();
  await expect(page.getByTestId("cam-shot-flat")).toBeEnabled();
});

test("req_12_018_late_answer_does_not_undo_a_change", async ({ page }) => {
  writeFileSync(`${test.info().project.outputDir}/fake-camera.png`, png(64, 48, () => 100));
  const { id } = (await run(page, "camera.devices")).devices.find((d: any) => d.name === "Kamera próbna");
  await run(page, "camera.save", { name: "USB", source: { kind: "usb", device: id } });
  await page.getByTestId("camera-btn").click();
  const auto = page.getByTestId("cam-auto-exposure");
  await expect(auto).toBeChecked();
  // starszy odczyt regulacji dochodzi z opóźnieniem
  await bc(page, (b) => {
    const execute = b.rpc.execute.bind(b.rpc);
    let reads = 0;
    b.rpc.execute = async (id: string, params: unknown) => {
      const r = await execute(id, params);
      if (id === "camera.controls" && ++reads === 1) {
        await new Promise((done) => setTimeout(done, 1500));
        document.body.dataset.late = "true";
      }
      return r;
    };
  });
  const usb = page.getByTestId("cam-pick-USB");
  await usb.click();
  await usb.click();
  await page.getByTestId("cam-ctl-exposure").fill("-1");
  await expect(auto).not.toBeChecked();
  await expect(page.locator("body")).toHaveAttribute("data-late", "true");
  await page.waitForTimeout(200);
  await expect(auto).not.toBeChecked();
});

test("req_12_018_req_12_019_usb_controls_and_presets", async ({ page }) => {
  writeFileSync(`${test.info().project.outputDir}/fake-camera.png`, png(640, 480, () => 100));
  await page.getByTestId("camera-btn").click();
  await expect(page.getByTestId("cam-device")).toContainText("Kamera próbna");
  await page.getByTestId("cam-name").fill("USB");
  await page.getByTestId("cam-save").click();
  await page.getByTestId("cam-tab-picture").click();
  const exposure = page.getByTestId("cam-ctl-exposure");
  await expect(exposure).toBeVisible();
  await expect(page.getByTestId("cam-auto-exposure")).toBeChecked();
  await exposure.fill("-1");
  await expect(page.getByTestId("cam-auto-exposure")).not.toBeChecked();
  expect(await untitled(page)).toEqual([]);
  const level = () => page.getByTestId("cam-live-USB").evaluate((e: HTMLImageElement) => {
    const c = document.createElement("canvas");
    const g = c.getContext("2d")!;
    g.drawImage(e, 0, 0);
    return g.getImageData(5, 5, 1, 1).data[0];
  });
  await expect.poll(level).toBeLessThan(60);
  await page.getByTestId("cam-preset").fill("Ciemno");
  await page.getByTestId("cam-preset-save").click();
  await expect(page.locator(".cam-preset")).toContainText("Ciemno");
  await page.getByTestId("cam-auto-exposure").check();
  await expect.poll(level).toBeGreaterThan(90);
  await page.getByTestId("cam-preset-apply-0").click();
  await expect.poll(level).toBeLessThan(60);
  await page.getByTestId("cam-preset-remove-0").click();
  await expect(page.locator(".cam-preset")).toHaveCount(0);
});
