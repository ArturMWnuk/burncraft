// Zrzuty ekranu do procedur ręcznych M4 (docs/procedures/M4-gui-checks.md): okna Biblioteka
// materiałów (REQ-03-043) i Test materiałowy. Tylko na żądanie: BC_SCREENSHOTS=1 npx playwright test procedures-m4

import { expect, Page, test } from "@playwright/test";
import { bc, resetDocument } from "./helpers";

declare const process: { env: Record<string, string | undefined> };

const OUT = "../docs/procedures/img/m4";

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
