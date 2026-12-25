// Okno „Płytka PCB” (REQ-11-042): negatyw warstwy miedzi z plików Gerber do wypalania
// farby. Każda kontrolka to polecenie rejestru (REQ-01-029); okno działa po polsku
// i po angielsku. Pliki wzorcowe: crates/bc-io/tests/fixtures/pcb (płytka 40 × 30 mm).

import { expect, Page, test } from "@playwright/test";
import { bc, objects, pickPath, resetDocument } from "./helpers";

// ścieżki względem katalogu hosta (web/)
const DIR = "../crates/bc-io/tests/fixtures/pcb";
const TOP = `${DIR}/demo-F_Cu.gbr`;
const BOTTOM = `${DIR}/demo-B_Cu.gbr`;

async function lang(page: Page, l: string) {
  await bc(page, `async (b) => { await b.rpc.execute("prefs.set", { key: "ui.lang", value: "${l}" }); await b.loadPrefs(); }`);
}

const log = (page: Page) => bc<string[]>(page, (b) => [...b.commandLog]);

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => localStorage.clear());
  await resetDocument(page);
  await lang(page, "pl");
  await bc(page, (b) => (b.commandLog = []));
});

test.afterEach(async ({ page }) => {
  await lang(page, "pl");
});

test("req_11_042_pcb_window_from_toolbar_makes_mask", async ({ page }) => {
  const btn = page.getByTestId("tb-pcb");
  await expect(btn).toHaveAttribute("data-command", "pcb.open");
  await btn.click();
  const dlg = page.getByTestId("pcb-dialog");
  await expect(dlg).toBeVisible();
  await expect(dlg.locator("h2")).toHaveText("Płytka PCB: wypalanie farby");
  await expect(page.getByTestId("pcb-run")).toBeDisabled();
  // miedź wybrana w oknie plików; obrys i otwory z tego samego folderu dopisują się same
  await page.getByTestId("pcb-copper-browse").click();
  await pickPath(page, TOP);
  await expect(page.getByTestId("pcb-copper")).toHaveValue(TOP);
  await expect(page.getByTestId("pcb-outline")).toHaveValue(/demo-Edge_Cuts\.gbr$/);
  await expect(page.getByTestId("pcb-drills")).toHaveValue(/demo-PTH\.drl$/);
  await page.getByTestId("pcb-run").click();
  await expect(page.getByTestId("pcb-result")).toContainText("40 × 30 mm");
  await expect(page.getByTestId("pcb-result")).toContainText("5");
  await expect(page.getByTestId("pcb-warnings").locator("li")).toHaveCount(0);
  // grupa z obszarem wypalania i pomocnicza grupa z miedzią
  await expect.poll(() => objects(page)).toBe(2);
  expect(await log(page)).toContain("pcb.etch_mask");
  // moc i prędkość ustawia się w oknie warstwy
  await page.getByTestId("pcb-layer").click();
  await expect(dlg).toBeHidden();
  await expect(page.locator(".dialog.layer-settings")).toBeVisible();
  await bc(page, (b) => b.exec("layer.settings_close"));
  // jedno cofnięcie usuwa cały wynik
  await page.getByTestId("tb-edit.undo").click();
  await expect.poll(() => objects(page)).toBe(0);
});

test("req_11_042_pcb_window_warnings_and_bottom_side_in_english", async ({ page }) => {
  await lang(page, "en");
  await bc(page, `(b) => b.exec("pcb.open", { path: "${TOP}" })`);
  const dlg = page.getByTestId("pcb-dialog");
  await expect(dlg.locator("h2")).toHaveText("PCB: burning off paint");
  await expect(page.getByTestId("pcb-outline")).toHaveValue(/demo-Edge_Cuts\.gbr$/);
  await page.getByTestId("pcb-beam").fill("0,25");
  await page.getByTestId("pcb-run").click();
  const warn = page.getByTestId("pcb-warnings");
  await expect(warn).toContainText("0.2 mm");
  await expect(warn).toContainText("short");
  // błąd zostaje w oknie, dokument bez zmian
  const n = await objects(page);
  await page.getByTestId("pcb-copper").fill(`${DIR}/nie-ma.gbr`);
  await page.getByTestId("pcb-run").click();
  await expect(page.getByTestId("pcb-error")).not.toBeEmpty();
  expect(await objects(page)).toBe(n);
  // dół: lustro
  await page.getByTestId("pcb-copper").fill(BOTTOM);
  await page.getByTestId("pcb-run").click();
  await expect(page.getByTestId("pcb-result")).toContainText("mirrored");
  await page.getByTestId("pcb-close").click();
  await expect(dlg).toBeHidden();
  expect(await bc(page, (b) => b.modal)).toBe(false);
});

test("req_02_082_import_of_gerber_offers_mask_or_plain_drawing", async ({ page }) => {
  await page.getByTestId("tb-file.import").click();
  await pickPath(page, TOP);
  await expect(page.getByTestId("pcb-dialog")).toBeVisible();
  await expect(page.getByTestId("pcb-copper")).toHaveValue(TOP);
  await page.getByTestId("pcb-import-only").click();
  await expect(page.getByTestId("pcb-dialog")).toBeHidden();
  // jedna grupa z 6 kształtami miedzi
  await expect.poll(() => objects(page)).toBe(1);
  expect(await bc(page, (b) => b.scene.objects[0].polylines.length)).toBeGreaterThanOrEqual(6);
  expect(await log(page)).toContain("file.import");
});

test("req_11_042_every_pcb_control_is_a_command_with_title", async ({ page }) => {
  for (const l of ["pl", "en"]) {
    await lang(page, l);
    await bc(page, `(b) => b.exec("pcb.open", { path: "${TOP}" })`);
    await expect(page.getByTestId("pcb-outline")).toHaveValue(/Edge_Cuts/);
    const bad = await bc<string[]>(page, (b) => {
      const els = document.querySelectorAll<HTMLElement>("[data-testid=pcb-dialog] button, [data-testid=pcb-dialog] input, [data-testid=pcb-dialog] select");
      const out = [...els].filter((e) => !e.title || !b.commands.has(e.dataset.command)).map((e) => e.dataset.testid ?? e.outerHTML);
      // brakujące tłumaczenie pokazuje sam klucz
      const text = document.querySelector("[data-testid=pcb-dialog]")!.textContent ?? "";
      if (/pcb-[a-z]/.test(text)) out.push(text);
      return els.length > 12 ? out : [`za mało kontrolek: ${els.length}`];
    });
    expect(bad).toEqual([]);
    await page.keyboard.press("Escape");
    await expect(page.getByTestId("pcb-dialog")).toBeHidden();
  }
});
