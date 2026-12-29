// M5.3 (ADR 0024): okno „Obrotnica i tryby specjalne”, jog obrotnicy w oknie Przesuń, ramka
// powtarzana i import modelu 3D. Maszyną jest emulator z osią A i pochyloną powierzchnią.

import { expect, Page, test } from "@playwright/test";
import { mkdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { bc, pickPath, resetDocument, showTab } from "./helpers";

const DIR = join(tmpdir(), `bc-e2e-rotary-${process.pid}`);
const LASER = "Laser z obrotnicą";
const PRODUCT = "Kubek testowy";

const run = <T = any>(page: Page, id: string, params: unknown = {}) => bc<T>(page, `(b) => b.rpc.execute(${JSON.stringify(id)}, ${JSON.stringify(params)})`);
const refresh = (page: Page) => bc(page, (b) => b.refresh());

async function lang(page: Page, l: string) {
  await bc(page, `async (b) => { await b.rpc.execute("prefs.set", { key: "ui.lang", value: "${l}" }); await b.loadPrefs(); }`);
}

const untitled = (page: Page, box: string) => bc<string[]>(page, `(b) => [...document.querySelectorAll('[data-testid="${box}"] :is(button, input, select, textarea)')]
  .filter((e) => !b.commands.has(e.dataset.command ?? "") || !(e.getAttribute("title") ?? "").trim() || /\\.title|^(rot|jog|laser)-/.test(e.getAttribute("title") ?? ""))
  .map((e) => e.dataset.testid + " " + e.dataset.command)`);

async function clean(page: Page) {
  await bc(page, `async (b) => {
    await b.rpc.execute("machine.disconnect", {}).catch(() => undefined);
    await b.rpc.execute("machine.profile_delete", { name: "${LASER}" }).catch(() => undefined);
    await b.rpc.execute("rotary.preset_delete", { name: "${PRODUCT}" });
  }`);
}

async function connect(page: Page, transport: object = { axis_a: true }) {
  await run(page, "machine.profile_save", { profile: { name: LASER, transport: { kind: "emulator", variant: "grblhal", ...transport } } });
  await run(page, "machine.connect", { name: LASER });
  await refresh(page);
}

const machine = (page: Page) => run(page, "machine.status");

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

test("req_11_001_req_11_005_req_11_006_rotary_settings_and_products", async ({ page }) => {
  await run(page, "shape.rect", { x: 20, y: 0, w: 60, h: 40, layer: 0 });
  await connect(page);
  await page.getByTestId("rotary-btn").click();
  await expect(page.getByTestId("rot-no-presets")).toBeVisible();
  await expect(page.getByTestId("rot-full")).toBeDisabled();
  await page.getByTestId("rot-enabled").check();
  await expect(page.getByTestId("rot-roller")).toBeVisible();
  await page.getByTestId("rot-kind").selectOption("chuck");
  await expect(page.getByTestId("rot-roller")).toBeHidden();
  await page.getByTestId("rot-axis").selectOption("a");
  await page.getByTestId("rot-object").fill("80");
  await page.getByTestId("rot-mm").fill("360");
  await page.getByTestId("rot-section").fill("abc");
  await page.getByTestId("rot-save").click();
  await expect(page.getByTestId("rot-error")).toContainText("Wysokość sekcji");
  await page.getByTestId("rot-section").fill("12,5");
  await page.getByTestId("rot-save").click();
  await expect(page.getByTestId("rot-message")).toHaveText("Zapisano. Obrotnica jest włączona.");
  await expect(page.getByTestId("rot-info")).toHaveText("Obwód 251,33 mm. Ćwierć obrotu to 90 mm ruchu osi.");
  expect((await run(page, "rotary.settings")).settings).toMatchObject({ enabled: true, kind: "chuck", axis: "a", object_diameter: 80, mm_per_rev: 360, section: 12.5 });
  expect(await untitled(page, "rot-dialog")).toEqual([]);
  // obrót kontrolny
  await page.getByTestId("rot-turn-90").click();
  await expect.poll(async () => (await machine(page)).state.a).toBe(90);
  await page.getByTestId("rot-full").click();
  await expect.poll(async () => (await machine(page)).state.a).toBe(450);
  // produkt: zapis, zmiana, przywrócenie
  await page.getByTestId("rot-preset-name").fill(PRODUCT);
  await page.getByTestId("rot-preset-save").click();
  await expect(page.getByTestId("rot-message")).toHaveText(`Zapisano: ${PRODUCT}.`);
  await page.getByTestId("rot-object").fill("65");
  await page.getByTestId("rot-taper").check();
  await page.getByTestId("rot-d1").fill("60");
  await page.getByTestId("rot-d0").fill("65");
  await page.getByTestId("rot-save").click();
  await expect.poll(async () => (await run(page, "rotary.settings")).settings.taper?.diameter).toEqual([65, 60]);
  await page.getByTestId("rot-preset").selectOption(PRODUCT);
  await page.getByTestId("rot-preset-apply").click();
  await expect(page.getByTestId("rot-object")).toHaveValue("80");
  await expect(page.getByTestId("rot-taper")).not.toBeChecked();
  await page.getByTestId("rot-close").click();
  // wskaźnik na kanwie prowadzi z powrotem do okna
  await expect(page.getByTestId("modes")).toContainText("Obrotnica włączona");
  await page.getByTestId("modes-open").click();
  await expect(page.getByTestId("rot-dialog")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("rot-dialog")).toBeHidden();
  await lang(page, "en");
  await expect(page.getByTestId("modes")).toContainText("Rotary on");
});

test("req_11_001_slow_loading_does_not_undo_input", async ({ page }) => {
  await bc(page, (b) => {
    const execute = b.rpc.execute.bind(b.rpc);
    b.rpc.execute = async (id: string, params: any) => {
      if (id === "rotary.presets") await new Promise((r) => setTimeout(r, 1500));
      return execute(id, params);
    };
  });
  await page.getByTestId("rotary-btn").click();
  await expect(page.getByTestId("rot-close")).toBeVisible();
  await page.getByTestId("rot-enabled").check();
  await page.waitForTimeout(2000);
  await expect(page.getByTestId("rot-enabled")).toBeChecked();
  // przełączenie zakładki nie gubi wpisanych wartości
  await page.getByTestId("rot-object").fill("71");
  await page.getByTestId("rot-tab-source").click();
  await page.getByTestId("rot-tab-rotary").click();
  await expect(page.getByTestId("rot-object")).toHaveValue("71");
});

test("req_03_036_jog_in_move_panel_follows_the_mode", async ({ page }) => {
  await connect(page);
  await showTab(page, "machine");
  await expect(page.getByTestId("jog-x-plus")).toBeEnabled();
  await expect(page.getByTestId("jog-rotary")).toBeHidden();
  await run(page, "rotary.settings", { settings: { enabled: true, kind: "chuck", axis: "a", mm_per_rev: 360 } });
  await refresh(page);
  await expect(page.getByTestId("jog-rotary")).toBeVisible();
  await page.getByTestId("jog-r-90").click();
  await expect.poll(async () => (await machine(page)).state.a).toBe(90);
  await page.getByTestId("jog-r--10").click();
  await expect.poll(async () => (await machine(page)).state.a).toBe(80);
  expect(await untitled(page, "jog-rotary")).toEqual([]);
  // podajnik: te same przyciski przesuwają materiał o milimetry
  await run(page, "feeder.settings", { settings: { enabled: true, axis: "a", axis_per_mm: 2 } });
  await refresh(page);
  await page.getByTestId("jog-r-10").click();
  await expect.poll(async () => (await machine(page)).state.a).toBe(100);
  // ręczny podajnik nie ma czym ruszać
  await run(page, "feeder.settings", { settings: { axis: "manual" } });
  await refresh(page);
  await expect(page.getByTestId("jog-rotary")).toBeHidden();
  await run(page, "rotary.settings", { settings: { enabled: true } });
  await run(page, "machine.disconnect");
  await refresh(page);
  await expect(page.getByTestId("jog-r-90")).toBeDisabled();
});

test("req_11_018_req_11_024_feeder_and_laser_names", async ({ page }) => {
  await run(page, "shape.rect", { x: 20, y: 0, w: 60, h: 500, layer: 0 });
  await refresh(page);
  await page.getByTestId("rotary-btn").click();
  await page.getByTestId("rot-tab-feeder").click();
  await page.getByTestId("rot-f-enabled").check();
  await page.getByTestId("rot-f-section").fill("200");
  await expect(page.getByTestId("rot-f-mm")).toBeHidden();
  expect(await untitled(page, "rot-dialog")).toEqual([]);
  await page.getByTestId("rot-f-save").click();
  await expect(page.getByTestId("rot-message")).toHaveText("Zapisano. Podajnik jest włączony.");
  // zadanie ma przerwy na przesunięcie materiału
  const job = await run(page, "plan.job", {});
  expect(job.warnings.map((w: any) => w.code)).not.toContain("out_of_bed");
  await page.getByTestId("rot-tab-source").click();
  await page.getByTestId("rot-s-enabled").check();
  await page.getByTestId("rot-s-name1").fill("Dioda 20 W");
  await page.getByTestId("rot-s-name2").fill("IR 2 W");
  await page.getByTestId("rot-s-x").fill("12,5");
  expect(await untitled(page, "rot-dialog")).toEqual([]);
  await page.getByTestId("rot-s-save").click();
  await expect(page.getByTestId("rot-message")).toHaveText("Zapisano.");
  expect((await run(page, "gcode.settings", { settings: {} })).laser2).toMatchObject({ enabled: true, offset: [12.5, 0], name1: "Dioda 20 W", name2: "IR 2 W" });
  await page.getByTestId("rot-close").click();
  // nazwy są widoczne tam, gdzie ustawia się moc drugiego lasera
  await bc(page, (b) => b.exec("layer.settings_open", { index: 0, tab: "advanced" }));
  await expect(page.getByTestId("ls-sources")).toHaveText("Laser 1: Dioda 20 W. Laser 2: IR 2 W.");
});

test("req_11_019_center_of_a_round_object", async ({ page }) => {
  await connect(page);
  await page.getByTestId("rotary-btn").click();
  await page.getByTestId("rot-tab-center").click();
  await expect(page.getByTestId("rot-point-add")).toBeEnabled();
  // okrąg o środku (100, 80) i promieniu 30
  for (const [x, y] of [[130, 80], [100, 110], [70, 80]]) {
    await run(page, "device.move_to", { x, y });
    await expect(page.getByTestId("rot-head")).toHaveText(`Głowica: ${x}; ${y} mm`);
    await page.getByTestId("rot-point-add").click();
  }
  await expect(page.getByTestId("rot-points").locator("li")).toHaveCount(3);
  await expect(page.getByTestId("rot-center")).toHaveText("Środek: 100; 80 mm. Średnica: 60 mm. Największy błąd: 0 mm.");
  expect(await untitled(page, "rot-dialog")).toEqual([]);
  await page.getByTestId("rot-center-use").click();
  await expect.poll(async () => (await run(page, "rotary.settings")).settings.object_diameter).toBe(60);
  await page.getByTestId("rot-center-origin").click();
  await expect(page.getByTestId("rot-head")).toHaveText("Głowica: 0; 0 mm");
  expect((await machine(page)).state.mpos.slice(0, 2)).toEqual([100, 80]);
  await page.getByTestId("rot-points-clear").click();
  await expect(page.getByTestId("rot-center")).toBeHidden();
});

test("req_11_031_height_map_measured_and_stopped", async ({ page }) => {
  await run(page, "shape.rect", { x: 100, y: 80, w: 60, h: 40, layer: 0 });
  await connect(page, { probe: [-5, 0.02, -0.01] });
  await page.getByTestId("rotary-btn").click();
  await page.getByTestId("rot-tab-height").click();
  await expect(page.getByTestId("rot-height")).toHaveText("Nie ma mapy wysokości.");
  await expect(page.getByTestId("rot-probe")).toBeEnabled();
  await page.getByTestId("rot-rows").fill("2");
  expect(await untitled(page, "rot-dialog")).toEqual([]);
  await page.getByTestId("rot-probe").click();
  await expect(page.getByTestId("rot-message")).toContainText("Pomiar gotowy", { timeout: 30_000 });
  await expect(page.getByTestId("rot-map").locator("td")).toHaveCount(6);
  await expect(page.getByTestId("rot-height")).toContainText("Mapa działa");
  const map = (await run(page, "height.status")).map;
  // Z = −5 + 0,02·x − 0,01·y w rogach obszaru zadania
  expect(map.area).toEqual([100, 80, 160, 120]);
  expect(map.z[0]).toBeCloseTo(-3.8, 2);
  expect(map.z[5]).toBeCloseTo(-3, 2);
  // przerwany pomiar nie zostawia mapy
  await page.getByTestId("rot-cols").fill("10");
  await page.getByTestId("rot-rows").fill("10");
  await page.getByTestId("rot-probe").click();
  await expect(page.getByTestId("rot-height")).toContainText("z 100 punktów");
  await page.getByTestId("rot-probe-stop").click();
  await expect(page.getByTestId("rot-message")).toHaveText("Pomiar przerwany.");
  await expect(page.getByTestId("rot-height")).toHaveText("Nie ma mapy wysokości.");
  await page.getByTestId("rot-close").click();
  await expect(page.getByTestId("modes")).toBeHidden();
});

test("req_10_011_alternating_frame_until_stopped", async ({ page }) => {
  await run(page, "shape.ellipse", { cx: 130, cy: 100, rx: 30, ry: 20, layer: 0 });
  await connect(page, { speed: 1 });
  await showTab(page, "machine");
  await page.getByTestId("laser-frame-kind").selectOption("both");
  await page.getByTestId("laser-frame-repeat").selectOption("1000");
  await page.getByTestId("laser-frame").click();
  await expect.poll(async () => (await run(page, "job.status")).status).toBe("running");
  await expect(page.getByTestId("laser-start")).toBeDisabled();
  await page.getByTestId("laser-stop").click();
  await expect.poll(async () => (await run(page, "job.status")).status).not.toBe("running");
  // jedno obejście prostokąta jak dotąd
  await page.getByTestId("laser-frame-kind").selectOption("rect");
  await page.getByTestId("laser-frame-repeat").selectOption("1");
});

test("req_02_105_model_imported_as_depth_map", async ({ page }) => {
  const path = join(DIR, "klin.obj");
  writeFileSync(path, "v 0 0 0\nv 40 0 0\nv 40 30 3\nv 0 30 3\nf 1 2 3 4\n");
  await page.getByTestId("tb-file.import").click();
  await pickPath(page, path);
  await expect.poll(() => bc<number>(page, (b) => b.scene.objects.length)).toBe(1);
  const o = await bc<any>(page, (b) => b.scene.objects[0]);
  expect(o.type).toBe("image");
  expect(o.bbox[2] - o.bbox[0]).toBeCloseTo(40, 3);
  expect(o.bbox[3] - o.bbox[1]).toBeCloseTo(30, 3);
});
