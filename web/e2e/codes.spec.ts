// Okna „Kod” i „Dane zmienne” (M4.5, ADR 0020). Poprawność samych kodów sprawdza niezależny
// dekoder w crates/bc-codes/tests/decode.rs.

import { expect, Page, test } from "@playwright/test";
import { mkdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { bc, objects, pickPath, resetDocument } from "./helpers";

const DIR = join(tmpdir(), `bc-e2e-codes-${process.pid}`);
const CSV = join(DIR, "ludzie.csv");

const run = <T = any>(page: Page, id: string, params: unknown = {}) => bc<T>(page, `(b) => b.rpc.execute(${JSON.stringify(id)}, ${JSON.stringify(params)})`);
const data = (page: Page) => run(page, "data.info");
/** Treść pierwszego obiektu z danymi. */
const value = (page: Page) => data(page).then((d) => d.objects[0]?.value ?? null);
const code = (page: Page) => bc<any>(page, async (b) => {
  const o = b.scene.objects.find((o: any) => o.type === "code");
  return o ? b.rpc.execute("code.info", { id: o.id }) : null;
});

async function lang(page: Page, l: string) {
  await bc(page, `async (b) => { await b.rpc.execute("prefs.set", { key: "ui.lang", value: "${l}" }); await b.loadPrefs(); }`);
}

const untitled = (page: Page, dialog: string) => bc<string[]>(page, `(b) => [...document.querySelectorAll('[data-testid="${dialog}"] :is(button, input, select, textarea)')]
  .filter((e) => !b.commands.has(e.dataset.command ?? "") || !(e.getAttribute("title") ?? "").trim() || (e.getAttribute("title") ?? "").includes(".title"))
  .map((e) => e.dataset.testid + " " + e.dataset.command)`);

test.beforeAll(() => {
  mkdirSync(DIR, { recursive: true });
  writeFileSync(CSV, "Imię;Dział\nŻaneta;Biuro\nJan;\nEwa;Hala\n");
});

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => localStorage.clear());
  await resetDocument(page);
  await lang(page, "pl");
});

test.afterAll(() => rmSync(DIR, { recursive: true, force: true }));

test("req_04_010_code_window_adds_and_edits", async ({ page }) => {
  await page.getByTestId("code-btn").click();
  await page.getByTestId("code-data").fill("https://example.com");
  await expect(page.locator(".code-picture path")).toHaveAttribute("d", /^M/);
  await expect(page.getByTestId("code-size")).toContainText("25 × 25");
  // opis podglądu zostaje po przerysowaniu okna
  await lang(page, "en");
  await expect(page.getByTestId("code-size")).toHaveText("16.5 × 16.5 mm, modules: 25 × 25");
  await lang(page, "pl");
  await expect(page.getByTestId("code-size")).toHaveText("16,5 × 16,5 mm, moduły: 25 × 25");
  await page.getByTestId("code-module").fill("0,8");
  await page.getByTestId("code-correction").selectOption("H");
  await page.getByTestId("code-apply").click();
  await expect.poll(() => objects(page)).toBe(1);
  await expect.poll(() => code(page).then((c) => [c?.spec.module, c?.spec.correction])).toEqual([0.8, "H"]);
  // dodany kod jest od razu edytowany
  await expect(page.getByTestId("code-apply")).toHaveText("Zastosuj");
  await page.getByTestId("code-symbology").selectOption("ean13");
  await page.getByTestId("code-data").fill("abc");
  await expect(page.getByTestId("code-problem")).not.toBeEmpty();
  await page.getByTestId("code-apply").click();
  await expect(page.getByTestId("code-error")).not.toBeEmpty();
  expect((await code(page)).spec.symbology).toBe("qr");
  // błąd nie kasuje wpisanych zmian
  await expect(page.getByTestId("code-data")).toHaveValue("abc");
  await page.getByTestId("code-data").fill("590123412345");
  await expect(page.getByTestId("code-encoded")).toContainText("5901234123457");
  await page.getByTestId("code-height").fill("20");
  await page.getByTestId("code-invert").check();
  await page.getByTestId("code-apply").click();
  await expect.poll(() => code(page).then((c) => [c.spec.symbology, c.spec.height, c.spec.invert])).toEqual(["ean13", 20, true]);
  expect(await objects(page)).toBe(1);
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("code-dialog")).toBeHidden();
});

test("req_05_026_031_serial_number_and_record_preview", async ({ page }) => {
  await page.getByTestId("data-btn").click();
  await page.getByTestId("data-start").fill("7");
  await page.getByTestId("data-save-field").click();
  await expect(page.getByTestId("data-field-nr")).toContainText("0007");
  await page.getByTestId("data-close").click();
  await page.getByTestId("text-btn").click();
  await page.getByTestId("txt-text").fill("SN-{nr}");
  await page.getByTestId("txt-variable").check();
  await page.getByTestId("txt-apply").click();
  await expect.poll(() => value(page)).toBe("SN-0007");
  // okno tekstu pokazuje szablon
  await expect(page.getByTestId("txt-text")).toHaveValue("SN-{nr}");
  await page.getByTestId("txt-close").click();
  const before = await bc<string>(page, (b) => b.scene.objects[0].hash);
  await page.getByTestId("data-btn").click();
  // formularz nowego pola nie podsuwa nazwy, która już istnieje
  await expect(page.getByTestId("data-name")).toHaveValue("");
  await page.getByTestId("data-next").click();
  await expect(page.getByTestId("data-current")).toHaveText("Rekord 2");
  await expect.poll(() => value(page)).toBe("SN-0008");
  await expect.poll(() => bc<string>(page, (b) => b.scene.objects[0].hash)).not.toBe(before);
  await page.getByTestId("data-record").fill("20");
  await page.getByTestId("data-record").press("Enter");
  await expect.poll(() => value(page)).toBe("SN-0026");
  await page.getByTestId("data-first").click();
  await expect(page.getByTestId("data-prev")).toBeDisabled();
  // edycja istniejącego pola
  await page.getByTestId("data-name").fill("inne");
  await page.getByTestId("data-edit-nr").click();
  await expect(page.getByTestId("data-name")).toHaveValue("nr");
  await expect(page.getByTestId("data-start")).toHaveValue("7");
  await page.getByTestId("data-digits").fill("2");
  await page.getByTestId("data-save-field").click();
  await expect.poll(() => value(page)).toBe("SN-07");
});

test("req_05_028_030_csv_file_and_merge", async ({ page }) => {
  await run(page, "text.add", { text: "{Imię}\n{Dział}", x: 20, y: 60, variable: true });
  await expect.poll(() => objects(page)).toBe(1);
  await page.getByTestId("data-btn").click();
  await expect(page.locator('[data-testid^="data-object-"] .error')).toContainText("Imię");
  await page.getByTestId("data-add-file").click();
  await pickPath(page, CSV);
  await expect(page.getByTestId("data-source-ludzie")).toContainText("Żaneta");
  await expect(page.getByTestId("data-current")).toHaveText("Rekord 1 z 3");
  await expect(page.locator('[data-testid^="data-object-"] .error')).toHaveCount(0);
  await page.locator('[data-testid^="data-skip-"]').check();
  await expect.poll(() => data(page).then((d) => d.objects[0].skip_empty_lines)).toBe(true);
  await page.getByTestId("data-close").click();
  await bc(page, async (b) => b.rpc.execute("selection.set", { ids: [b.scene.objects[0].id] }));
  await expect.poll(() => bc(page, (b) => b.scene.selection.length)).toBe(1);
  await page.getByTestId("data-btn").click();
  await page.getByTestId("data-columns").fill("3");
  await page.getByTestId("data-merge").click();
  await expect(page.getByTestId("data-message")).toContainText("3");
  await expect.poll(() => data(page).then((d) => d.objects.map((o: any) => o.value))).toEqual(["Żaneta\nBiuro", "Jan\n", "Ewa\nHala"]);
  // całe scalanie to jeden krok cofania
  await run(page, "edit.undo");
  await expect.poll(() => objects(page)).toBe(1);
});

test("req_05_032_number_advances_in_open_window", async ({ page }) => {
  const off = () => bc(page, async (b) => {
    for (const n of (await b.rpc.execute("machine.list", {})).connected) await b.rpc.execute("machine.disconnect", { device: n });
  });
  await off();
  try {
    await run(page, "machine.connect", { name: "Symulator" });
    await run(page, "data.field_set", { name: "nr", field: { kind: "serial", start: 1 } });
    const c = await run(page, "code.add", { symbology: "data_matrix", data: "{nr}", variable: true, module: 0.5, x: 1, y: 1 });
    await run(page, "layer.set", { index: c.layer, speed: 300, power_max: 20 });
    await run(page, "layer.params", { index: c.layer, params: { interval: 0.5 } });
    await page.getByTestId("data-btn").click();
    await expect(page.getByTestId("data-current")).toHaveText("Rekord 1");
    await run(page, "job.start");
    // nikt nie zmienia rekordu ręcznie: robi to zakończone zadanie
    await expect(page.getByTestId("data-current")).toHaveText("Rekord 2", { timeout: 30_000 });
    await expect.poll(() => value(page)).toBe("2");
  } finally {
    await off();
  }
});

test("req_01_029_code_and_data_controls_are_registry_commands", async ({ page }) => {
  await run(page, "data.field_set", { name: "nr", field: { kind: "serial" } });
  await run(page, "data.source_add", { path: CSV });
  await run(page, "text.add", { text: "{Imię}\n{nr}", x: 20, y: 60, variable: true });
  for (const l of ["pl", "en"]) {
    await lang(page, l);
    await page.getByTestId("data-btn").click();
    await expect(page.getByTestId("data-source-ludzie")).toBeVisible();
    expect(await untitled(page, "data-dialog")).toEqual([]);
    await page.getByTestId("data-kind").selectOption("date");
    await expect(page.getByTestId("data-format")).toBeVisible();
    expect(await untitled(page, "data-dialog")).toEqual([]);
    await page.getByTestId("data-kind").selectOption("serial");
    await page.getByTestId("data-close").click();
    await page.getByTestId("code-btn").click();
    for (const s of ["qr", "code39", "pdf417", "april_tag"]) {
      await page.getByTestId("code-symbology").selectOption(s);
      expect(await untitled(page, "code-dialog")).toEqual([]);
    }
    // żaden tekst nie jest gołym kluczem tłumaczenia
    const shown = await page.getByTestId("code-dialog").innerText();
    expect(shown).not.toMatch(/\bcode-[a-z]/);
    expect(shown).toContain("SN-{nr}");
    await page.getByTestId("code-close").click();
  }
});
