// Zrzuty ekranu do procedur ręcznych M5 (docs/procedures/M5-gui-checks.md): okna Kamera,
// Print & Cut i Materiał oraz nakładka. Obraz „kamery” jest rysowany w teście. Tylko na żądanie:
// BC_SCREENSHOTS=1 npx playwright test procedures-m5

import { expect, Page, test } from "@playwright/test";
import { mkdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { bc, resetDocument } from "./helpers";
import { photo, Pose, project } from "./sheet";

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

type Point = [number, number];

/** Kamera wyrównana wprost z geometrii zdjęcia. */
async function aligned(page: Page, pose: Pose, data: Buffer, more: object = {}) {
  const fresh = !(await run(page, "camera.list")).cameras.length;
  await show(page, "Pokrywa", data);
  if (!fresh) return;
  if (Object.keys(more).length) await run(page, "camera.save", { name: "Pokrywa", old: "Pokrywa", ...more });
  const [cx, cy] = pose.at;
  await run(page, "camera.align", { size: pose.size, points: [[-60, -40], [60, -40], [60, 40], [-60, 40], [10, 5]].map(([x, y]) => ({ px: project(pose, cx + x, cy + y), mm: [cx + x, cy + y] })) });
}

/** Wielokąty (mm) w podanych barwach na ciemnym stole. */
async function table(page: Page, pose: Pose, shapes: [string, Point[]][]): Promise<Buffer> {
  const px = JSON.stringify(shapes.map(([c, s]) => [c, s.map(([x, y]) => project(pose, x, y))]));
  return Buffer.from(await bc<string>(page, `() => {
    const c = document.createElement("canvas");
    [c.width, c.height] = ${JSON.stringify(pose.size)};
    const g = c.getContext("2d");
    g.fillStyle = "#33363a";
    g.fillRect(0, 0, c.width, c.height);
    for (const [color, s] of ${px}) { g.fillStyle = color; g.beginPath(); s.forEach((p) => g.lineTo(p[0], p[1])); g.fill(); }
    return c.toDataURL("image/png").split(",")[1];
  }`), "base64");
}

const box = (x: number, y: number, w: number, h: number): Point[] => [[x, y], [x + w, y], [x + w, y + h], [x, y + h]];
const turn = (pts: Point[], angle: number, dx: number, dy: number): Point[] => {
  const [c, s] = [Math.cos((angle * Math.PI) / 180), Math.sin((angle * Math.PI) / 180)];
  return pts.map(([x, y]) => [c * x - s * y + dx, s * x + c * y + dy]);
};

test("screens_m5_print_and_cut", async ({ page }) => {
  mkdirSync(DIR, { recursive: true });
  await page.addInitScript(() => localStorage.clear());
  await resetDocument(page);
  await lang(page, "pl");
  const refresh = () => bc(page, (b) => b.refresh());
  const dialog = async (cls: string, name: string) => {
    await page.waitForTimeout(500);
    await page.locator(`.dialog.${cls}`).screenshot({ path: `${OUT}/${name}.png` });
  };

  // print & cut: wydruk przesunięty i obrócony
  await run(page, "shape.ellipse", { cx: 200, cy: 190, rx: 60, ry: 40, layer: 0 });
  await run(page, "shape.ellipse", { cx: 200, cy: 190, rx: 30, ry: 12, layer: 0 });
  await run(page, "pnc.marks_add", { size: 18, margin: 8 });
  await refresh();
  await aligned(page, LID, await photo(page, { ...LID, at: [LID.at[0] - 18, LID.at[1] - 12], tilt: [6, -4, 9] }));
  await run(page, "camera.overlay_update");
  await refresh();
  await page.getByTestId("pnc-btn").click();
  await page.getByTestId("pnc-detect").click();
  await expect(page.getByTestId("pnc-message")).toContainText("4 z 4");
  await page.getByTestId("pnc-apply").click();
  await expect(page.getByTestId("pnc-result")).toBeVisible();
  await dialog("pnc", "pnc");
  await lang(page, "en");
  await dialog("pnc", "pnc-en");
  await lang(page, "pl");
  await page.getByTestId("pnc-close").click();
  await page.waitForTimeout(600);
  await page.screenshot({ path: `${OUT}/pnc-canvas.png` });

  // materiał: resztka z wyciętym oknem
  await run(page, "document.new");
  await run(page, "camera.overlay_clear");
  await run(page, "shape.ellipse", { cx: 160, cy: 190, rx: 30, ry: 25, layer: 0 });
  await run(page, "shape.rect", { x: 215, y: 175, w: 25, h: 18, layer: 0 });
  await refresh();
  const scrap = (angle: number, x: number, y: number) => table(page, LID, [["#c8a878", turn(box(-90, -55, 180, 110), angle, x, y)], ["#33363a", turn(box(30, -25, 40, 35), angle, x, y)]]);
  // nowe zdjęcie w tej samej kamerze
  await aligned(page, LID, await scrap(0, 200, 190));
  await page.getByTestId("stock-btn").click();
  await page.getByTestId("stock-detect").click();
  await expect(page.getByTestId("stock-fits")).toContainText("1 ob.");
  await dialog("stock", "stock");
  await run(page, "object.delete", { ids: [await bc<number>(page, (b) => b.scene.objects[1].id)] });
  await page.getByTestId("stock-reference").click();
  await expect(page.getByTestId("stock-message")).toContainText("zapamiętany");
  await aligned(page, LID, await scrap(14, 215, 200));
  await page.getByTestId("stock-follow").click();
  await expect(page.getByTestId("pnc-result")).toBeVisible();
  await expect(page.getByTestId("stock-fits")).toContainText("Cały projekt");
  await dialog("stock", "stock-follow");
  await page.getByTestId("stock-close").click();

  // kamera na głowicy: skanowanie na emulatorze
  for (const c of (await run(page, "camera.list")).cameras) await run(page, "camera.remove", { name: c.name });
  await run(page, "document.new");
  await run(page, "machine.profile_save", { profile: { name: "Emulator GRBL", transport: { kind: "emulator", variant: "grbl11" }, workspace: [400, 300] } });
  await run(page, "machine.connect", { name: "Emulator GRBL" });
  const pose = (x: number, y: number): Pose => ({ size: [640, 480], f: 600, at: [x, y], z: 245 });
  const see = (x: number, y: number) => table(page, pose(x, y), [["#c8a878", box(90, 80, 220, 130)], ["#33363a", box(150, 110, 50, 40)], ["#8fb0c8", box(20, 230, 90, 50)]]);
  await run(page, "device.move_to", { x: 200, y: 150 });
  await expect.poll(async () => (await run(page, "machine.status")).head).toEqual([200, 150]);
  await expect.poll(async () => (await run(page, "machine.status")).state.state).toBe("idle");
  await aligned(page, pose(200, 150), await see(200, 150), { on_head: true });
  await page.exposeFunction("see", async (x: number, y: number) => writeFileSync(join(DIR, "Pokrywa.png"), await see(x, y)));
  await bc(page, (b) => {
    const execute = b.rpc.execute.bind(b.rpc);
    b.rpc.execute = async (id: string, params: any) => {
      if (id === "camera.scan_shot") await (window as any).see(...(await execute("machine.status", {})).head);
      return execute(id, params);
    };
  });
  await refresh();
  await page.getByTestId("camera-btn").click();
  await page.getByTestId("cam-tab-overlay").click();
  await page.getByTestId("cam-scan").click();
  await expect(page.getByTestId("cam-message")).toContainText("Obraz", { timeout: 60_000 });
  await page.getByTestId("cam-close").click();
  await page.waitForTimeout(600);
  await page.screenshot({ path: `${OUT}/scan.png` });

  await run(page, "camera.remove", { name: "Pokrywa" });
  await run(page, "camera.overlay_clear");
  await run(page, "machine.disconnect");
  await run(page, "machine.profile_delete", { name: "Emulator GRBL" });
  rmSync(DIR, { recursive: true, force: true });
});

test("screens_m5_rotary", async ({ page }) => {
  await page.addInitScript(() => localStorage.clear());
  await resetDocument(page);
  await lang(page, "pl");
  const refresh = () => bc(page, (b) => b.refresh());
  const dialog = async (name: string) => {
    await page.waitForTimeout(500);
    await page.locator(".dialog.rotary").screenshot({ path: `${OUT}/${name}.png` });
  };
  await run(page, "shape.ellipse", { cx: 150, cy: 110, rx: 60, ry: 40, layer: 0 });
  await run(page, "machine.profile_save", { profile: { name: "Emulator GRBL", transport: { kind: "emulator", variant: "grblhal", axis_a: true, probe: [-5, 0.02, -0.01] }, workspace: [400, 300] } });
  await run(page, "machine.connect", { name: "Emulator GRBL" });
  await run(page, "rotary.settings", { settings: { enabled: true, kind: "chuck", axis: "a", mm_per_rev: 360, object_diameter: 82 } });
  await run(page, "rotary.preset_save", { name: "Kubek 330 ml" });
  await refresh();
  await page.getByTestId("rotary-btn").click();
  await expect(page.getByTestId("rot-turn-90")).toBeEnabled();
  await dialog("rotary");
  await lang(page, "en");
  await dialog("rotary-en");
  await lang(page, "pl");
  await page.getByTestId("rot-tab-feeder").click();
  await dialog("rotary-feeder");
  await page.getByTestId("rot-tab-source").click();
  await dialog("rotary-source");
  await page.getByTestId("rot-close").click();
  await bc(page, `async (b) => { b.exec("panel.show", { tab: "machine" }); await b.machine.afterList(); }`);
  await page.waitForTimeout(600);
  await page.screenshot({ path: `${OUT}/rotary-window.png` });
  await page.getByTestId("jog-rotary").scrollIntoViewIfNeeded();
  await page.waitForTimeout(300);
  await page.screenshot({ path: `${OUT}/rotary-jog.png` });

  await run(page, "rotary.settings", { settings: { enabled: false } });
  await page.getByTestId("rotary-btn").click();
  await page.getByTestId("rot-tab-center").click();
  for (const [x, y] of [[180, 120], [140, 160], [100, 120]]) {
    await run(page, "device.move_to", { x, y });
    await expect(page.getByTestId("rot-head")).toHaveText(`Głowica: ${x}; ${y} mm`);
    await page.getByTestId("rot-point-add").click();
  }
  await expect(page.getByTestId("rot-center")).toBeVisible();
  await dialog("rotary-center");
  await page.getByTestId("rot-tab-height").click();
  await page.getByTestId("rot-probe").click();
  await expect(page.getByTestId("rot-map")).toBeVisible({ timeout: 60_000 });
  await dialog("rotary-height");
  await page.getByTestId("rot-close").click();
  await run(page, "machine.disconnect");
  await run(page, "machine.profile_delete", { name: "Emulator GRBL" });
  await run(page, "rotary.preset_delete", { name: "Kubek 330 ml" });
});
