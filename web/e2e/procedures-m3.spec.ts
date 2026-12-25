// Zrzuty ekranu do procedur ręcznych M3 (docs/procedures/M3-gui-checks.md): kreator USB,
// przewodnik sterownika, K40 bez PWM (pole mocy nieaktywne, REQ-13-045), płyta K40 i okno
// Lista plików na sterowniku (REQ-03-042, emulator FluidNC jako urządzenie). Uruchamiane tylko na żądanie: BC_SCREENSHOTS=1 npx playwright test procedures-m3
// Urządzenia: fikcyjne USB (BURNCRAFT_FAKE_USB=1 w konfiguracji Playwright).

import { expect, Page, test } from "@playwright/test";
import { bc, resetDocument, showTab } from "./helpers";

declare const process: { env: Record<string, string | undefined> };
declare const Buffer: { from(data: string): any };

const OUT = "../docs/procedures/img/m3";

test.skip(!process.env.BC_SCREENSHOTS, "zrzuty do procedur: BC_SCREENSHOTS=1");
test.setTimeout(120_000);
// wyższe okno: całe okno Laser z sekcjami K40 i USB mieści się nad paskiem sterowania
test.use({ viewport: { width: 1280, height: 1000 } });

async function lang(page: Page, l: string) {
  await bc(page, `async (b) => { await b.rpc.execute("prefs.set", { key: "ui.lang", value: "${l}" }); await b.loadPrefs(); }`);
}

test.beforeEach(async ({ page }) => {
  await resetDocument(page);
  await lang(page, "pl");
  await showTab(page, "machine");
});

test.afterEach(async ({ page }) => {
  await lang(page, "pl");
});

test("screens_m3_usb_find_and_driver_guide", async ({ page }) => {
  await page.getByTestId("laser-find").click();
  await expect(page.getByTestId("laser-usb-0")).toBeVisible({ timeout: 30_000 });
  await page.waitForTimeout(200);
  const panel = page.getByTestId("panel-laser");
  await panel.screenshot({ path: `${OUT}/usb-found.png` });
  await page.getByTestId("laser-usb-0-guide").click();
  await expect(page.getByTestId("laser-usb-guide")).toBeVisible();
  await page.waitForTimeout(200);
  await page.locator(".dialog.usb-guide").screenshot({ path: `${OUT}/usb-guide-winusb.png` });
  await page.getByTestId("laser-usb-guide-close").click();
  // ten sam przewodnik po angielsku
  await lang(page, "en");
  await page.getByTestId("laser-find").click();
  await expect(page.getByTestId("laser-usb-0")).toBeVisible({ timeout: 30_000 });
  await page.getByTestId("laser-usb-0-guide").click();
  await expect(page.getByTestId("laser-usb-guide")).toBeVisible();
  await page.waitForTimeout(200);
  await page.locator(".dialog.usb-guide").screenshot({ path: `${OUT}/usb-guide-winusb-en.png` });
  await page.getByTestId("laser-usb-guide-close").click();
});

async function k40Cleanup(page: Page) {
  await bc(page, async (b) => {
    const l = await b.rpc.execute("machine.list", {});
    for (const n of l.connected) await b.rpc.execute("machine.disconnect", { device: n });
    await b.refresh();
  });
}

test("screens_m3_k40_no_pwm_power_field", async ({ page }) => {
  await k40Cleanup(page);
  await bc(page, async (b) => {
    await b.rpc.execute("shape.rect", { x: 20, y: 20, w: 40, h: 25, layer: 0 });
    await b.rpc.execute("layer.set", { index: 0, speed: 100, power_max: 40, air_assist: false });
    await b.refresh();
  });
  for (const l of ["pl", "en"]) {
    await lang(page, l);
    await page.getByTestId("laser-device").selectOption("Symulator K40 (Lihuiyu)");
    await page.getByTestId("laser-connect").click();
    await expect(page.getByTestId("laser-state")).toHaveAttribute("data-state", "idle", { timeout: 15_000 });
    await expect(page.getByTestId("layer-0-power")).toBeDisabled();
    await page.waitForTimeout(200);
    const sfx = l === "pl" ? "" : "-en";
    await showTab(page, "project");
    await expect(page.getByTestId("layers-no-pwm")).toBeVisible();
    await page.getByTestId("panel-layers").screenshot({ path: `${OUT}/k40-layers-no-pwm${sfx}.png` });
    await showTab(page, "machine");
    await page.getByTestId("panel-laser").screenshot({ path: `${OUT}/k40-laser-board${sfx}.png` });
    await bc(page, (b) => b.exec("layer.settings_open", { index: 0 }));
    await expect(page.getByTestId("ls-no-pwm")).toBeVisible();
    await page.waitForTimeout(200);
    await page.locator(".dialog.layer-settings").screenshot({ path: `${OUT}/k40-layer-settings-no-pwm${sfx}.png` });
    await bc(page, (b) => b.exec("layer.settings_close"));
    await k40Cleanup(page);
  }
  // urządzenie z PWM (GRBL): pole mocy aktywne, bez komunikatu
  await lang(page, "pl");
  await page.getByTestId("laser-device").selectOption("Symulator");
  await page.getByTestId("laser-connect").click();
  await expect(page.getByTestId("layer-0-power")).toBeEnabled();
  await page.waitForTimeout(200);
  await showTab(page, "project");
  await page.getByTestId("panel-layers").screenshot({ path: `${OUT}/k40-layers-grbl-pwm.png` });
  await showTab(page, "machine");
  await k40Cleanup(page);
});

test("screens_m3_driver_files_window", async ({ page }) => {
  await k40Cleanup(page);
  await bc(page, async (b) => {
    await b.rpc.execute("machine.profile_save", {
      profile: { name: "FluidNC (emulator)", driver: "grbl", transport: { kind: "emulator", variant: "fluidnc" }, workspace: [400, 300] },
    });
    await b.rpc.execute("shape.rect", { x: 20, y: 20, w: 40, h: 25, layer: 0 });
    await b.rpc.execute("layer.set", { index: 0, speed: 100, power_max: 40, air_assist: false });
    await b.refresh();
    await b.machine.reload();
  });
  const box = page.locator(".dialog.driver-files");
  for (const l of ["pl", "en"]) {
    await lang(page, l);
    const sfx = l === "pl" ? "" : "-en";
    await page.getByTestId("laser-device").selectOption("FluidNC (emulator)");
    await page.getByTestId("laser-connect").click();
    await expect(page.getByTestId("laser-state")).toHaveAttribute("data-state", "idle", { timeout: 15_000 });
    await page.getByTestId("laser-files").click();
    await expect(page.getByTestId("files-empty")).toBeVisible();
    await page.waitForTimeout(200);
    await box.screenshot({ path: `${OUT}/files-empty${sfx}.png` });
    await page.getByTestId("files-name").fill("/sd/prostokat.gcode");
    await page.getByTestId("files-upload-project").click();
    await expect(page.locator("[data-testid^='files-row-']")).toHaveCount(1);
    await page.getByTestId("files-file-input").setInputFiles({ name: "test-ramki.gcode", mimeType: "text/plain", buffer: Buffer.from("G21 G90\nG0 X5 Y5\nG1 X25 F600 S300 M3\nM5\n") });
    await expect(page.locator("[data-testid^='files-row-']")).toHaveCount(2);
    await page.waitForTimeout(200);
    await box.screenshot({ path: `${OUT}/files-list${sfx}.png` });
    await page.getByTestId("files-delete-1").click();
    await expect(page.getByTestId("files-delete-confirm-1")).toBeVisible();
    await page.waitForTimeout(200);
    await box.screenshot({ path: `${OUT}/files-delete-confirm${sfx}.png` });
    await page.getByTestId("files-delete-cancel-1").click();
    await page.getByTestId("files-close").click();
    if (l === "pl") await page.getByTestId("panel-laser").screenshot({ path: `${OUT}/files-laser-button.png` });
    await k40Cleanup(page);
  }
  // K40: brak pamięci plików
  await lang(page, "pl");
  await page.getByTestId("laser-device").selectOption("Symulator K40 (Lihuiyu)");
  await page.getByTestId("laser-connect").click();
  await expect(page.getByTestId("laser-state")).toHaveAttribute("data-state", "idle", { timeout: 15_000 });
  await page.getByTestId("laser-files").click();
  await expect(page.getByTestId("files-unsupported")).toBeVisible();
  await page.waitForTimeout(200);
  await box.screenshot({ path: `${OUT}/files-k40-unsupported.png` });
  await page.getByTestId("files-close").click();
  await k40Cleanup(page);
  await bc(page, async (b) => {
    await b.rpc.execute("machine.profile_delete", { name: "FluidNC (emulator)" });
    await b.machine.reload();
  });
});

test("screens_m3_pcb_window", async ({ page }) => {
  const dir = "../crates/bc-io/tests/fixtures/pcb";
  await page.addInitScript(() => localStorage.clear());
  for (const l of ["pl", "en"]) {
    const sfx = l === "pl" ? "" : "-en";
    await resetDocument(page);
    await bc(page, `async (b) => { await b.rpc.execute("prefs.set", { key: "ui.lang", value: "${l}" }); await b.loadPrefs(); }`);
    await bc(page, `(b) => b.exec("pcb.open", { path: "${dir}/demo-F_Cu.gbr" })`);
    const box = page.locator(".dialog.pcb");
    await expect(page.getByTestId("pcb-outline")).toHaveValue(/Edge_Cuts/);
    // zrzuty trafiają do publicznego repozytorium: bez pełnej ścieżki z nazwą konta
    await page.getByTestId("pcb-outline").fill(`${dir}/demo-Edge_Cuts.gbr`);
    await page.getByTestId("pcb-drills").fill(`${dir}/demo-PTH.drl`);
    await box.screenshot({ path: `${OUT}/pcb-window${sfx}.png` });
    await page.getByTestId("pcb-beam").fill("0,25");
    await page.getByTestId("pcb-run").click();
    await expect(page.getByTestId("pcb-warnings").locator("li")).toHaveCount(1);
    await box.screenshot({ path: `${OUT}/pcb-warning${sfx}.png` });
    await page.getByTestId("pcb-beam").fill("0,1");
    await page.getByTestId("pcb-run").click();
    await expect(page.getByTestId("pcb-warnings").locator("li")).toHaveCount(0);
    await page.getByTestId("pcb-close").click();
    await page.getByTestId("zoom-selection").click();
    await page.waitForTimeout(400);
    await page.screenshot({ path: `${OUT}/pcb-mask${sfx}.png` });
    await bc(page, `(b) => b.exec("preview.open", {})`);
    await page.waitForTimeout(2000);
    await page.locator(".dialog.preview").screenshot({ path: `${OUT}/pcb-preview${sfx}.png` });
    await bc(page, (b) => b.exec("preview.close"));
  }
  await bc(page, `async (b) => { await b.rpc.execute("prefs.set", { key: "ui.lang", value: "pl" }); await b.loadPrefs(); }`);
});
