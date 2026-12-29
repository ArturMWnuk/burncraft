// M5.2 (ADR 0023): okna „Print & Cut” i „Materiał”, skanowanie stołu kamerą na głowicy
// i wskaźnik korekty. Maszyną jest emulator, kamerą plik ze zdjęciem narysowanym w teście.

import { expect, Page, test } from "@playwright/test";
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { bc, pickPath, resetDocument, screenOf } from "./helpers";
import { png } from "./png";
import { photo, Pose, project } from "./sheet";

type Point = [number, number];
const DIR = join(tmpdir(), `bc-e2e-pnc-${process.pid}`);
const POSE: Pose = { size: [1600, 1500], f: 1500, at: [205, 195], z: 480, tilt: [6, -4, 3] };
const LASER = "Laser z punktem";

const run = <T = any>(page: Page, id: string, params: unknown = {}) => bc<T>(page, `(b) => b.rpc.execute(${JSON.stringify(id)}, ${JSON.stringify(params)})`);
const refresh = (page: Page) => bc(page, (b) => b.refresh());

async function lang(page: Page, l: string) {
  await bc(page, `async (b) => { await b.rpc.execute("prefs.set", { key: "ui.lang", value: "${l}" }); await b.loadPrefs(); }`);
}

const untitled = (page: Page, dialog: string) => bc<string[]>(page, `(b) => [...document.querySelectorAll('[data-testid="${dialog}"] :is(button, input, select, textarea)')]
  .filter((e) => !b.commands.has(e.dataset.command ?? "") || !(e.getAttribute("title") ?? "").trim() || (e.getAttribute("title") ?? "").includes(".title"))
  .map((e) => e.dataset.testid + " " + e.dataset.command)`);

async function clean(page: Page) {
  await bc(page, async (b) => {
    for (const c of (await b.rpc.execute("camera.list", {})).cameras) await b.rpc.execute("camera.remove", { name: c.name });
    await b.rpc.execute("camera.overlay_clear", {});
    await b.rpc.execute("machine.disconnect", {}).catch(() => undefined);
    await b.rpc.execute("machine.profile_delete", { name: "Laser z punktem" }).catch(() => undefined);
  });
}

async function connect(page: Page, more: object = {}) {
  await run(page, "machine.profile_save", { profile: { name: LASER, transport: { kind: "emulator", variant: "grbl11" }, ...more } });
  await run(page, "machine.connect", { name: LASER });
  await refresh(page);
}

/** Kamera plikowa wyrównana do stołu wprost z geometrii zdjęcia. */
async function camera(page: Page, pose: Pose, data: Buffer, shift: Point = [0, 0], more: object = {}) {
  const path = join(DIR, "kamera.png");
  writeFileSync(path, data);
  if ((await run(page, "camera.list")).cameras.length) return;
  await run(page, "camera.save", { name: "Góra", source: { kind: "file", path }, ...more });
  const [cx, cy] = pose.at;
  const points = [[-60, -40], [60, -40], [60, 40], [-60, 40], [10, 5]].map(([x, y]) => ({ px: project(pose, cx + x, cy + y), mm: [cx + x + shift[0], cy + y + shift[1]] }));
  await run(page, "camera.align", { size: pose.size, points });
}

/** Zdjęcie jasnych wielokątów (mm) na ciemnym stole; `cut` to dziury. */
async function table(page: Page, pose: Pose, shapes: Point[][], cut: Point[][] = []): Promise<Buffer> {
  const px = (list: Point[][]) => JSON.stringify(list.map((s) => s.map(([x, y]) => project(pose, x, y))));
  return Buffer.from(await bc<string>(page, `() => {
    const c = document.createElement("canvas");
    [c.width, c.height] = ${JSON.stringify(pose.size)};
    const g = c.getContext("2d");
    const fill = (color, list) => { g.fillStyle = color; for (const s of list) { g.beginPath(); s.forEach((p) => g.lineTo(p[0], p[1])); g.fill(); } };
    g.fillStyle = "#2c2f33";
    g.fillRect(0, 0, c.width, c.height);
    fill("#d2b48c", ${px(shapes)});
    fill("#2c2f33", ${px(cut)});
    return c.toDataURL("image/png").split(",")[1];
  }`), "base64");
}

const turn = (pts: Point[], angle: number, dx: number, dy: number): Point[] => {
  const [c, s] = [Math.cos((angle * Math.PI) / 180), Math.sin((angle * Math.PI) / 180)];
  return pts.map(([x, y]) => [c * x - s * y + dx, s * x + c * y + dy]);
};
const rect = (x: number, y: number, w: number, h: number): Point[] => [[x, y], [x + w, y], [x + w, y + h], [x, y + h]];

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

test("req_11_012_req_11_015_marks_measured_with_head_and_pointer", async ({ page }) => {
  await run(page, "shape.rect", { x: 100, y: 100, w: 80, h: 50, layer: 0 });
  await connect(page);
  await page.getByTestId("pnc-btn").click();
  await expect(page.getByTestId("pnc-none")).toBeVisible();
  await expect(page.getByTestId("pnc-head")).toContainText("Głowica: 0; 0 mm");
  await page.getByTestId("pnc-count").selectOption("2");
  await page.getByTestId("pnc-kind").selectOption("cross");
  await page.getByTestId("pnc-add").click();
  await expect(page.getByTestId("pnc-marks").locator("tbody tr")).toHaveCount(2);
  expect(await untitled(page, "pnc-dialog")).toEqual([]);
  // plik do druku
  await page.getByTestId("pnc-marks-save").click();
  const out = join(DIR, "znaczniki.svg");
  await pickPath(page, out);
  await expect(page.getByTestId("pnc-message")).toContainText("Znaczniki zapisane");
  expect(existsSync(out) && readFileSync(out, "utf8")).toContain("<svg");
  // przesunięcie punktu jest w profilu urządzenia
  await page.getByTestId("pnc-pointer-box").click();
  await page.getByTestId("pnc-off-x").fill("4");
  await page.getByTestId("pnc-off-y").fill("-2");
  await page.getByTestId("pnc-on-code").fill("M8");
  await page.getByTestId("pnc-off-code").fill("M9");
  await page.getByTestId("pnc-pointer-save").click();
  await expect(page.getByTestId("pnc-message")).toHaveText("Zapisano w profilu urządzenia.");
  const p = (await run(page, "machine.list")).profiles.find((x: any) => x.name === LASER);
  expect([p.pointer_offset, p.pointer_on, p.transport.kind]).toEqual([[4, -2], "M8", "emulator"]);
  await page.getByTestId("pnc-red-on").click();
  // pierwszy znacznik głowicą, z dojazdem strzałkami
  const marks: { design: Point }[] = (await run(page, "pnc.status")).marks;
  const head = async (x: number, y: number) => {
    const f = (v: number) => String(Math.round(v * 100) / 100).replace(".", ",");
    await expect(page.getByTestId("pnc-head")).toHaveText(`Głowica: ${f(x)}; ${f(y)} mm`);
  };
  const [a, b] = marks.map((m) => m.design);
  await page.getByTestId("pnc-go-0").click();
  await head(a[0], a[1]);
  await page.getByTestId("pnc-step").selectOption("10");
  await page.getByTestId("pnc-jog-right").click();
  await head(a[0] + 10, a[1]);
  await page.getByTestId("pnc-jog-up").click();
  await head(a[0] + 10, a[1] + 10);
  await page.getByTestId("pnc-set-0").click();
  await expect(page.getByTestId("pnc-mark-0")).toContainText("głowica");
  await expect(page.getByTestId("pnc-apply")).toBeDisabled();
  // drugi czerwonym punktem: program zna już przesunięcie arkusza
  await page.getByTestId("pnc-go-red-1").click();
  await head(b[0] + 10 - 4, b[1] + 10 + 2);
  await page.getByTestId("pnc-set-red-1").click();
  await expect(page.getByTestId("pnc-mark-1")).toContainText("punkt");
  await page.getByTestId("pnc-apply").click();
  await expect(page.getByTestId("pnc-result")).toContainText("Obrót 0°, środek projektu przesunięty o X 10 mm, Y 10 mm.");
  await page.getByTestId("pnc-close").click();
  // korekta działa po zamknięciu okna i jest to widać
  await expect(page.getByTestId("correction")).toContainText("Zadanie dopasowane do znaczników");
  expect((await run(page, "plan.job")).bbox.map(Math.round)).toEqual([110, 110, 190, 160]);
  await lang(page, "en");
  await expect(page.getByTestId("correction-clear")).toHaveText("Turn off");
  await page.getByTestId("correction-clear").click();
  await expect(page.getByTestId("correction")).toBeHidden();
  expect((await run(page, "plan.job")).bbox.map(Math.round)).toEqual([100, 100, 180, 150]);
});

test("req_11_013_req_11_014_req_12_025_camera_and_placed_outline", async ({ page }) => {
  await run(page, "shape.rect", { x: 120, y: 130, w: 100, h: 70, layer: 0 });
  await run(page, "pnc.marks_add", { size: 16 });
  await refresh(page);
  // wydruk położony krzywo: zdjęcie projektu przesunięte o 25 mm w prawo i 15 mm w górę
  const printed: Pose = { ...POSE, at: [POSE.at[0] - 25, POSE.at[1] - 15] };
  await camera(page, POSE, await photo(page, printed));
  await page.getByTestId("pnc-btn").click();
  await expect(page.getByTestId("pnc-detect-overlay")).toBeDisabled();
  await page.getByTestId("pnc-detect").click();
  await expect(page.getByTestId("pnc-message")).toHaveText("Znaleziono 4 z 4 znaczników. Teraz zastosuj korektę.");
  await page.getByTestId("pnc-apply").click();
  await expect(page.getByTestId("pnc-result")).toContainText("największy");
  expect(await untitled(page, "pnc-dialog")).toEqual([]);
  const { active } = await run(page, "pnc.status");
  expect(Math.abs(active.rotation)).toBeLessThan(0.3);
  expect(active.max).toBeLessThan(0.5);
  await page.getByTestId("pnc-close").click();
  // różowy obrys leży tam, gdzie pójdzie laser: na przesuniętej krawędzi prostokąta
  const m = (await bc<any>(page, (b) => b.scene.correction)).matrix as number[];
  const edge: Point = [m[0] * 220 + m[2] * 165 + m[4], m[1] * 220 + m[3] * 165 + m[5]];
  expect(Math.abs(edge[0] - 245)).toBeLessThan(0.7);
  expect(Math.abs(edge[1] - 180)).toBeLessThan(0.7);
  const pink = async ([x, y]: Point) => {
    const [sx, sy] = await screenOf(page, x, y);
    return page.evaluate(([sx, sy]) => {
      (window as any).burncraft.paint();
      const c = document.getElementById("canvas") as HTMLCanvasElement;
      const r = c.getBoundingClientRect();
      const k = c.width / r.width;
      const gl = c.getContext("webgl2")!;
      const n = 7;
      const px = new Uint8Array(4 * n * n);
      gl.readPixels(Math.round((sx - r.left) * k) - 3, Math.round((r.bottom - sy) * k) - 3, n, n, gl.RGBA, gl.UNSIGNED_BYTE, px);
      // wygładzanie rozkłada linię na dwa piksele, więc kolor bywa o połowę słabszy
      return Array.from({ length: n * n }, (_, i) => px[i * 4] - px[i * 4 + 1]).some((d) => d > 40);
    }, [sx, sy] as const);
  };
  await expect.poll(() => pink(edge)).toBe(true);
  await run(page, "pnc.clear");
  await expect(page.getByTestId("correction")).toBeHidden();
  expect(await pink(edge)).toBe(false);
});

test("req_12_024_req_12_026_material_window", async ({ page }) => {
  const sheet = rect(-80, -50, 160, 100);
  const hole = rect(30, -10, 30, 30);
  const place = (angle: number, x: number, y: number) => table(page, POSE, [turn(sheet, angle, x, y)], [turn(hole, angle, x, y)]);
  await run(page, "shape.rect", { x: 130, y: 160, w: 60, h: 40, layer: 0 });
  await camera(page, POSE, await place(0, 200, 190));
  await refresh(page);
  await page.getByTestId("stock-btn").click();
  await expect(page.getByTestId("stock-reference")).toBeDisabled();
  await page.getByTestId("stock-detect").click();
  await expect(page.getByTestId("stock-message")).toHaveText("Arkusze: 1. Wycięte miejsca: 1.");
  await expect(page.getByTestId("stock-sheet-0")).toContainText(/1(59|60)(,\d)? × (99|100)(,\d)? mm/);
  await expect(page.getByTestId("stock-fits")).toHaveText("Cały projekt mieści się na materiale.");
  await expect(page.locator(".stock-stage .hole")).toHaveCount(1);
  expect(await untitled(page, "stock-dialog")).toEqual([]);
  // obiekt na wyciętym miejscu
  await run(page, "shape.rect", { x: 235, y: 185, w: 20, h: 10, layer: 0 });
  await page.getByTestId("stock-detect").click();
  await expect(page.getByTestId("stock-fits")).toContainText("1 ob.");
  await expect(page.locator(".stock-stage .art.out")).toHaveCount(1);
  await run(page, "edit.undo");
  // śledzenie: arkusz przesuwa się, a zadanie idzie za nim
  await page.getByTestId("stock-reference").click();
  await expect(page.getByTestId("stock-message")).toHaveText("Arkusz zapamiętany.");
  await page.getByTestId("stock-track").check();
  const active = async () => (await run(page, "pnc.status")).active;
  await expect.poll(async () => (await active())?.origin).toBe("material");
  await camera(page, POSE, await place(12, 215, 180));
  await expect.poll(async () => Math.abs((await active()).rotation - 12), { timeout: 15_000 }).toBeLessThan(0.5);
  await camera(page, POSE, await place(-5, 190, 200));
  await expect.poll(async () => Math.abs((await active()).rotation + 5), { timeout: 15_000 }).toBeLessThan(0.5);
  await expect(page.getByTestId("stock-fits")).toHaveText("Cały projekt mieści się na materiale.");
  // zasłonięty stół nie gubi ostatniego położenia
  await camera(page, POSE, await table(page, POSE, []));
  await expect(page.getByTestId("stock-error")).toContainText("nie widać materiału", { timeout: 15_000 });
  expect(Math.abs((await active()).rotation + 5)).toBeLessThan(0.5);
  await page.getByTestId("stock-track").uncheck();
  await expect(page.getByTestId("stock-corner")).toBeEnabled();
  await camera(page, POSE, await place(-5, 190, 200));
  await page.getByTestId("stock-corner").click();
  const corner = turn([[-80, -50]], -5, 190, 200)[0];
  await expect.poll(async () => Math.hypot((await active()).shift[0] - corner[0], (await active()).shift[1] - corner[1])).toBeLessThan(1);
  // obrys w projekcie
  const before = await bc<number>(page, (b) => b.scene.objects.length);
  await page.getByTestId("stock-add").click();
  await expect.poll(() => bc<number>(page, (b) => b.scene.objects.length)).toBe(before + 1);
  await page.getByTestId("stock-clear").click();
  await expect.poll(active).toBeNull();
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("stock-dialog")).toBeHidden();
});

test("req_12_017_scan_with_camera_on_head", async ({ page }) => {
  await connect(page, { workspace: [400, 300] });
  await run(page, "camera.save", { name: "Góra", source: { kind: "file", path: join(DIR, "kamera.png") } });
  writeFileSync(join(DIR, "kamera.png"), png(64, 64, () => 90));
  await run(page, "camera.remove", { name: "Góra" });
  // kamera widzi około 260 × 200 mm wokół głowicy
  const pose = (x: number, y: number): Pose => ({ size: [640, 480], f: 600, at: [x, y], z: 245 });
  const sheet = rect(90, 80, 220, 130);
  const see = (x: number, y: number) => table(page, pose(x, y), [sheet]);
  await run(page, "device.move_to", { x: 200, y: 150 });
  await expect.poll(async () => (await run(page, "machine.status")).head).toEqual([200, 150]);
  await expect.poll(async () => (await run(page, "machine.status")).state.state).toBe("idle");
  await camera(page, pose(200, 150), await see(200, 150), [0, 0], { on_head: true });
  // „kamera” pokazuje to, co widać z bieżącej pozycji głowicy
  await page.exposeFunction("see", async (x: number, y: number) => writeFileSync(join(DIR, "kamera.png"), await see(x, y)));
  await bc(page, (b) => {
    const execute = b.rpc.execute.bind(b.rpc);
    b.rpc.execute = async (id: string, params: any) => {
      if (id === "camera.scan_shot") {
        const s = await execute("machine.status", {});
        await (window as any).see(...s.head);
      }
      return execute(id, params);
    };
  });
  await refresh(page);
  await page.getByTestId("camera-btn").click();
  await page.getByTestId("cam-tab-source").click();
  await expect(page.getByTestId("cam-on-head")).toBeChecked();
  await page.getByTestId("cam-tab-overlay").click();
  await expect(page.getByTestId("cam-scan-stop")).toBeDisabled();
  await page.getByTestId("cam-scan").click();
  await expect(page.getByTestId("cam-message")).toContainText("Obraz", { timeout: 40_000 });
  expect(await untitled(page, "cam-dialog")).toEqual([]);
  await page.getByTestId("cam-close").click();
  const { sheets } = await run(page, "stock.detect", { source: "overlay" });
  const [x, y] = sheets[0].rect.corners[0];
  expect(Math.hypot(x - 90, y - 80)).toBeLessThan(1.5);
  expect(Math.abs(sheets[0].rect.size[0] - 220)).toBeLessThan(1.5);
});
