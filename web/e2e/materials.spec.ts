// Okna „Biblioteka materiałów” (REQ-03-043, REQ-07-083…091) i „Test materiałowy”
// (REQ-07-094…103). Każda kontrolka to polecenie rejestru (REQ-01-029).

import { expect, Page, test } from "@playwright/test";
import { bc, objects, pickPath, resetDocument } from "./helpers";

const OUT = "test-results";

async function lang(page: Page, l: string) {
  await bc(page, `async (b) => { await b.rpc.execute("prefs.set", { key: "ui.lang", value: "${l}" }); await b.loadPrefs(); }`);
}

const run = <T = any>(page: Page, id: string, params: unknown = {}) => bc<T>(page, `(b) => b.rpc.execute(${JSON.stringify(id)}, ${JSON.stringify(params)})`);
const log = (page: Page) => bc<string[]>(page, (b) => [...b.commandLog]);

async function cleanup(page: Page) {
  await bc(page, async (b) => {
    const l = await b.rpc.execute("material.list", {});
    if (l.entries.length) await b.rpc.execute("material.delete", { ids: l.entries.map((e: any) => e.id) });
    for (const n of (await b.rpc.execute("machine.list", {})).connected) await b.rpc.execute("machine.disconnect", { device: n });
    await b.refresh();
  });
}

const entry = (o: Record<string, unknown> = {}) => ({
  material: "Sklejka", thickness: 3, operation: "Cięcie", source: "co2",
  settings: { mode: "line", speed: 12.5, power_max: 65, power_min: 40, passes: 2, params: { kerf: 0.08 } }, ...o,
});

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => localStorage.clear());
  await resetDocument(page);
  await lang(page, "pl");
  await cleanup(page);
  await bc(page, (b) => (b.commandLog = []));
});

test.afterEach(async ({ page }) => {
  await cleanup(page);
  await lang(page, "pl");
});

/** Kontrolki okna: polecenie z rejestru i podpowiedź. */
async function checkControls(page: Page, dialog: string) {
  const bad = await bc<string[]>(page, `(b) => [...document.querySelectorAll('[data-testid="${dialog}"] :is(button, input, select, textarea)')]
    .filter((e) => !b.commands.has(e.dataset.command ?? "") || !e.title.trim() || e.title.includes(".title"))
    .map((e) => e.dataset.testid + " " + e.dataset.command + " " + e.title)`);
  expect(bad).toEqual([]);
}

test("req_03_043_req_07_083_library_add_edit_apply_delete", async ({ page }) => {
  const btn = page.getByTestId("tb-materials");
  await expect(btn).toHaveAttribute("data-command", "material.open");
  await btn.click();
  const dlg = page.getByTestId("mat-dialog");
  await expect(dlg.locator("h2")).toHaveText("Biblioteka materiałów");
  await expect(page.getByTestId("mat-empty")).toContainText("Biblioteka jest pusta");
  // nowy wpis: ustawienia z aktywnej warstwy, przecinek dziesiętny
  await page.getByTestId("mat-new").click();
  await checkControls(page, "mat-dialog");
  await page.getByTestId("mat-material").fill("Sklejka");
  await page.getByTestId("mat-thickness").fill("3,5");
  await page.getByTestId("mat-operation").fill("Cięcie");
  await page.getByTestId("mat-speed").fill("12,5");
  await page.getByTestId("mat-power_max").fill("65");
  await page.getByTestId("mat-kerf").fill("0,08");
  await page.getByTestId("mat-source").selectOption("co2");
  await page.getByTestId("mat-lens").fill("50,8");
  await page.getByTestId("mat-note").fill("nadmuch 1 bar");
  await page.getByTestId("mat-save").click();
  await expect(page.getByTestId("mat-name")).toHaveText("Sklejka 3,5 mm – Cięcie");
  await expect(page.getByTestId("mat-settings")).toContainText("12,5 mm/s");
  await expect(page.getByTestId("mat-settings")).toContainText("50,8 mm");
  await expect(page.getByTestId("mat-note-text")).toHaveText("nadmuch 1 bar");
  // zastosowanie do wybranej warstwy
  await page.getByTestId("mat-layer").selectOption("3");
  await page.getByTestId("mat-apply").click();
  await expect(page.getByTestId("mat-message")).toContainText("Zastosowano");
  expect(await bc(page, (b) => [b.scene.layers[3].speed, b.scene.layers[3].power_max, b.scene.layers[3].params.kerf])).toEqual([12.5, 65, 0.08]);
  // zła liczba nie zapisuje wpisu
  await page.getByTestId("mat-edit").click();
  await page.getByTestId("mat-speed").fill("szybko");
  await page.getByTestId("mat-save").click();
  await expect(page.getByTestId("mat-error")).toContainText("Prędkość");
  await page.getByTestId("mat-speed").fill("20");
  await page.getByTestId("mat-save").click();
  await expect(page.getByTestId("mat-settings")).toContainText("20 mm/s");
  await checkControls(page, "mat-dialog");
  // usunięcie pyta o zgodę
  await page.getByTestId("mat-delete").click();
  await page.locator(".dialog.confirm button.danger, .dialog.confirm button.primary").first().click();
  await expect(page.getByTestId("mat-empty")).toBeVisible();
  const l = await log(page);
  for (const id of ["material.save", "material.apply", "material.delete"]) expect(l).toContain(id);
  await page.keyboard.press("Escape");
  await expect(dlg).toBeHidden();
});

test("req_07_084_req_15_048_search_and_filters", async ({ page }) => {
  await run(page, "material.save", { entry: entry() });
  await run(page, "material.save", { entry: entry({ thickness: 6, source: "diode" }) });
  await run(page, "material.save", { entry: entry({ material: "Akryl", device: "Inny laser" }) });
  await run(page, "machine.profile_save", { profile: { name: "Szybki test", transport: { kind: "emulator", variant: "grbl11" } } });
  await run(page, "machine.connect", { name: "Szybki test" });
  await bc(page, (b) => b.refresh());
  await page.getByTestId("tb-materials").click();
  const rows = page.locator('[data-testid^="mat-entry-"]');
  await expect(rows).toHaveCount(3);
  await page.getByTestId("mat-search").fill("sklejka 6 mm");
  await expect(rows).toHaveCount(1);
  await expect(page.getByTestId("mat-search")).toBeFocused();
  await page.getByTestId("mat-search").fill("ciecie");
  await expect(rows).toHaveCount(3);
  await page.getByTestId("mat-mine").check();
  await expect(rows).toHaveCount(2);
  await page.getByTestId("mat-filter").selectOption("diode");
  await expect(rows).toHaveCount(1);
  await page.getByTestId("mat-search").fill("korek");
  await expect(page.getByTestId("mat-empty")).toContainText("Żaden wpis");
  await run(page, "machine.disconnect", { device: "Szybki test" });
  await run(page, "machine.profile_delete", { name: "Szybki test" });
});

test("req_07_086_req_07_089_req_07_091_photos_export_and_merge", async ({ page }) => {
  await run(page, "material.save", { entry: entry() });
  await page.getByTestId("tb-materials").click();
  // zdjęcie z pliku (ikona programu jako przykład)
  await page.getByTestId("mat-photo-add").click();
  await pickPath(page, "e2e/fixtures/photo.png");
  await expect(page.getByTestId("mat-photo")).toHaveAttribute("src", /^data:image\/png;base64,/);
  await page.getByTestId("mat-export").click();
  await pickPath(page, `${OUT}/biblioteka.json`);
  await expect(page.getByTestId("mat-message")).toContainText("Zapisano wpisy: 1");
  // mój wpis zmieniony: przed połączeniem okno pokazuje różnicę
  await page.getByTestId("mat-edit").click();
  await page.getByTestId("mat-speed").fill("99");
  await page.getByTestId("mat-save").click();
  await page.getByTestId("mat-import").click();
  await pickPath(page, `${OUT}/biblioteka.json`);
  await expect(page.getByTestId("mat-merge-summary")).toContainText("Różne od Twoich: 1");
  await expect(page.getByTestId("mat-conflicts")).toContainText("Sklejka 3 mm");
  await expect(page.getByTestId("mat-merge-do")).toBeDisabled();
  await checkControls(page, "mat-dialog");
  await page.getByTestId("mat-conflict").selectOption("replace");
  await page.getByTestId("mat-merge-do").click();
  await expect(page.getByTestId("mat-settings")).toContainText("12,5 mm/s");
  await page.getByTestId("mat-photo-remove").click();
  await expect(page.getByTestId("mat-photo")).toHaveCount(0);
});

test("req_07_088_material_chosen_in_layer_settings", async ({ page }) => {
  await run(page, "material.save", { entry: entry() });
  await bc(page, (b) => b.exec("layer.settings_open", { index: 2 }));
  const pick = page.getByTestId("ls-material");
  await expect(pick.locator("option")).toHaveCount(2);
  await pick.selectOption({ label: "Sklejka 3 mm – Cięcie" });
  await page.getByTestId("ls-material-apply").click();
  await expect(page.getByTestId("ls-speed")).toHaveValue("12.5");
  await expect(page.getByTestId("ls-power_max")).toHaveValue("65");
  // nowy wpis z ustawień tej warstwy
  await page.getByTestId("ls-material-save").click();
  await expect(page.locator(".dialog.layer-settings")).toBeHidden();
  await expect(page.getByTestId("mat-speed")).toHaveValue("12,5");
});

test("req_07_094_req_07_099_test_plate_to_laser_and_library", async ({ page }) => {
  test.setTimeout(90_000);
  await run(page, "machine.profile_save", { profile: { name: "Szybki test", transport: { kind: "emulator", variant: "grbl11" } } });
  await page.getByTestId("tb-mattest").click();
  const dlg = page.getByTestId("mt-dialog");
  await expect(dlg.locator("h2")).toHaveText("Test materiałowy");
  await checkControls(page, "mt-dialog");
  await page.getByTestId("mt-x-steps").fill("3");
  await page.getByTestId("mt-x-from").fill("10");
  await page.getByTestId("mt-x-to").fill("30");
  await page.getByTestId("mt-y-steps").fill("2");
  await page.getByTestId("mt-width").fill("50");
  await page.getByTestId("mt-height").fill("40");
  await page.getByTestId("mt-interval").fill("1");
  await page.getByTestId("mt-title-text").fill("Sklejka 3 mm");
  await page.getByTestId("mt-create").click();
  await expect(page.locator('[data-testid^="mt-field-"]')).toHaveCount(6);
  await expect.poll(() => objects(page)).toBe(1);
  await expect(page.getByTestId("mt-warnings")).toHaveCount(0);
  // bez lasera nie da się wysłać
  await expect(page.getByTestId("mt-start")).toBeDisabled();
  await expect(page.getByTestId("mt-start-info")).toContainText("Połącz laser");
  await run(page, "machine.connect", { name: "Szybki test" });
  await bc(page, (b) => b.refresh());
  await page.getByTestId("mt-close").click();
  await page.getByTestId("tb-mattest").click();
  await expect(page.locator('[data-testid^="mt-field-"]')).toHaveCount(6);
  // pierwsze kliknięcie tylko pyta
  await page.getByTestId("mt-start").click();
  await expect(page.getByTestId("mt-start-info")).toContainText("Szybki test");
  expect(await log(page)).not.toContain("job.start");
  await page.getByTestId("mt-start").click();
  await expect(page.getByTestId("mt-start-info")).toContainText("Wysłano");
  await expect.poll(async () => (await run(page, "job.status")).status, { timeout: 60_000 }).toBe("done");
  // najlepsze pole do biblioteki
  await page.getByRole("button", { name: "Moc 20 %, Prędkość 500 mm/s" }).click();
  await expect(page.getByTestId("mt-chosen")).toContainText("Moc 20 %");
  await checkControls(page, "mt-dialog");
  await page.getByTestId("mt-save-material").fill("Sklejka");
  await page.getByTestId("mt-save-thickness").fill("3");
  await page.getByTestId("mt-save-operation").fill("Grawer");
  await page.getByTestId("mt-save").click();
  await expect(page.getByTestId("mt-saved")).toContainText("Zapisano");
  const e = (await run(page, "material.list")).entries[0];
  expect([e.settings.power_max, e.settings.speed, e.settings.mode, e.device]).toEqual([20, 500, "fill", "Szybki test"]);
  await run(page, "machine.disconnect", { device: "Szybki test" });
  await run(page, "machine.profile_delete", { name: "Szybki test" });
});

test("req_07_100_req_07_101_req_07_102_other_tests_in_english", async ({ page }) => {
  await lang(page, "en");
  await page.getByTestId("tb-mattest").click();
  await page.getByTestId("mt-kind-focus").click();
  await page.getByTestId("mt-create").click();
  await expect(page.getByTestId("mt-warnings")).toContainText("The Z axis is off");
  await page.getByTestId("mt-tilt").check();
  await page.getByTestId("mt-create").click();
  await expect(page.getByTestId("mt-warnings")).toHaveCount(0);
  for (const k of ["interval", "scan_offset"]) {
    await page.getByTestId(`mt-kind-${k}`).click();
    await checkControls(page, "mt-dialog");
    await page.getByTestId("mt-create").click();
    await expect(page.locator('[data-testid^="mt-field-"]')).toHaveCount(k === "interval" ? 6 : 7);
  }
  await expect.poll(() => objects(page)).toBe(4);
  // błąd zakresu pokazuje okno, dokument bez zmian
  await page.getByTestId("mt-width").fill("500");
  await page.getByTestId("mt-create").click();
  await expect(page.getByTestId("mt-error")).toContainText("400");
  expect(await objects(page)).toBe(4);
});

test("req_07_103_kerf_wizard", async ({ page }) => {
  await bc(page, (b) => b.exec("test.open", { kind: "kerf" }));
  await page.getByTestId("mt-width").fill("80");
  await page.getByTestId("mt-create").click();
  await expect(page.getByTestId("mt-nominal")).toHaveValue("80");
  await expect(page.getByTestId("mt-cuts")).toHaveValue("10");
  await page.getByTestId("mt-measured").fill("78,2");
  await page.getByTestId("mt-calc").click();
  await expect(page.getByTestId("mt-kerf-result")).toContainText("Kerf: 0,18 mm, kompensacja warstwy: 0,09 mm");
  await page.getByTestId("mt-kerf-layer").selectOption("4");
  await page.getByTestId("mt-calc").click();
  await expect(page.getByTestId("mt-kerf-result")).toContainText("Do warstwy wpisano 0,09");
  expect(await bc(page, (b) => b.scene.layers[4].params.kerf)).toBe(0.09);
  await checkControls(page, "mt-dialog");
});

test("req_07_095_own_cut_settings_in_properties", async ({ page }) => {
  const { id } = await run(page, "shape.rect", { x: 10, y: 10, w: 20, h: 20, layer: 0 });
  await run(page, "object.cut", { ids: [id], cut: { power_max: 30, speed: 50 } });
  await run(page, "selection.set", { ids: [id] });
  await bc(page, (b) => b.refresh());
  await expect(page.getByTestId("prop-cut")).toContainText("30 %");
  await page.getByTestId("prop-cut-clear").click();
  await expect(page.getByTestId("prop-cut")).toHaveCount(0);
});
