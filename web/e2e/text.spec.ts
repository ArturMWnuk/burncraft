// Tekst i fonty (M4.4, ADR 0019): narzędzie tekstu na obszarze roboczym, okno „Tekst”,
// tekst na ścieżce i Menedżer fontów. Wymiary fontu testowego: crates/bc-text/tests/text.rs.

import { expect, Page, test } from "@playwright/test";
import { copyFileSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { bc, clickWorld, dragWorld, objects, resetDocument, screenOf } from "./helpers";

const DIR = join(tmpdir(), `bc-e2e-text-${process.pid}`);
const FONTS = join(DIR, "fonty");
const SOURCE = join("..", "crates", "bc-text", "tests", "fonts");

const run = <T = any>(page: Page, id: string, params: unknown = {}) => bc<T>(page, `(b) => b.rpc.execute(${JSON.stringify(id)}, ${JSON.stringify(params)})`);
const info = (page: Page) => bc<any>(page, async (b) => b.rpc.execute("text.info", { id: b.scene.objects.find((o: any) => o.type === "text").id }));
const content = (page: Page) => info(page).then((i) => i.text);
const bbox = (page: Page) => bc<number[]>(page, (b) => b.scene.objects.find((o: any) => o.type === "text").bbox);

async function lang(page: Page, l: string) {
  await bc(page, `async (b) => { await b.rpc.execute("prefs.set", { key: "ui.lang", value: "${l}" }); await b.loadPrefs(); }`);
}

const untitled = (page: Page, dialog: string) => bc<string[]>(page, `(b) => [...document.querySelectorAll('[data-testid="${dialog}"] :is(button, input, select, textarea)')]
  .filter((e) => !b.commands.has(e.dataset.command ?? "") || !(e.getAttribute("title") ?? "").trim() || (e.getAttribute("title") ?? "").includes(".title"))
  .map((e) => e.dataset.testid + " " + e.dataset.command)`);

test.beforeAll(() => {
  mkdirSync(FONTS, { recursive: true });
  for (const f of ["BurnTest-Regular.ttf", "BurnTest-Bold.ttf"]) copyFileSync(join(SOURCE, f), join(FONTS, f));
});

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => localStorage.clear());
  await resetDocument(page);
  await lang(page, "pl");
  await run(page, "font.folders", { add: FONTS });
});

test.afterEach(async ({ page }) => {
  await run(page, "font.folders", { remove: FONTS }).catch(() => undefined);
  await run(page, "font.mark", { family: "BurnTest", favorite: false, hidden: false, categories: [] }).catch(() => undefined);
});

test.afterAll(() => rmSync(DIR, { recursive: true, force: true }));

test("req_04_009_text_tool_types_on_canvas", async ({ page }) => {
  await page.getByTestId("tool-text").click();
  await expect(page.getByTestId("tool-text")).toHaveAttribute("aria-pressed", "true");
  await clickWorld(page, 100, 100);
  await expect(page.getByTestId("text-edit")).toBeFocused();
  await page.keyboard.type("Zażółć gęślą");
  await page.keyboard.press("Enter");
  await page.keyboard.type("jaźń");
  // podgląd liter i kursor widać przed zatwierdzeniem, a projekt jest jeszcze pusty
  await expect.poll(() => bc(page, (b) => b.tool.preview().length)).toBeGreaterThan(10);
  expect(await objects(page)).toBe(0);
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("text-edit")).toBeHidden();
  await expect.poll(() => objects(page)).toBe(1);
  expect(await content(page)).toBe("Zażółć gęślą\njaźń");
  const b = await bbox(page);
  expect(Math.abs(b[0] - 100)).toBeLessThan(2);
  // całe pisanie to jeden krok cofania
  await run(page, "edit.undo");
  await expect.poll(() => objects(page)).toBe(0);
});

test("req_05_012_double_click_edits_in_place", async ({ page }) => {
  await run(page, "text.add", { text: "AB", x: 100, y: 100, font: "BurnTest", size: 20 });
  await expect.poll(() => objects(page)).toBe(1);
  const [x, y] = await screenOf(page, 108, 110);
  await page.mouse.dblclick(x, y);
  await expect(page.getByTestId("text-edit")).toBeFocused();
  await expect(page.getByTestId("text-edit")).toHaveValue("AB");
  await page.keyboard.press("End");
  await page.keyboard.type("Ć");
  await clickWorld(page, 300, 300);
  await expect.poll(() => content(page)).toBe("ABĆ");
  // pusty tekst usuwa obiekt
  await page.mouse.dblclick(x, y);
  await expect(page.getByTestId("text-edit")).toBeFocused();
  await page.keyboard.press("Control+a");
  await page.keyboard.press("Delete");
  await page.keyboard.press("Escape");
  await expect.poll(() => objects(page)).toBe(0);
});

test("req_05_012_click_places_the_caret", async ({ page }) => {
  await run(page, "text.add", { text: "ABCD", x: 100, y: 100, font: "BurnTest", size: 21 });
  await expect.poll(() => objects(page)).toBe(1);
  const [x, y] = await screenOf(page, 109, 110);
  await page.mouse.dblclick(x, y);
  // litera ma 18 mm; klik przy x = 137 trafia między B i C
  await clickWorld(page, 137, 110);
  await page.keyboard.type("x");
  await page.keyboard.press("Escape");
  await expect.poll(() => content(page)).toBe("ABxCD");
});

test("req_02_014_drag_makes_a_frame", async ({ page }) => {
  await page.getByTestId("tool-text").click();
  await dragWorld(page, [50, 200], [110, 150]);
  await expect(page.getByTestId("text-edit")).toBeFocused();
  await page.keyboard.type("jeden dwa trzy cztery pięć sześć siedem");
  await page.keyboard.press("Escape");
  await expect.poll(() => objects(page)).toBe(1);
  const i = await info(page);
  expect(i.spec.flow.kind).toBe("frame");
  expect(i.spec.flow.w).toBeCloseTo(60, 0);
  expect(i.lines).toBeGreaterThan(1);
  const b = await bbox(page);
  expect(b[2]).toBeLessThanOrEqual(110.5);
});

test("req_05_013_text_dialog", async ({ page }) => {
  await run(page, "text.add", { text: "AB", x: 100, y: 100, font: "BurnTest", size: 7 });
  await expect.poll(() => objects(page)).toBe(1);
  await page.getByTestId("text-btn").click();
  await expect(page.getByTestId("txt-dialog")).toBeVisible();
  expect(await untitled(page, "txt-dialog")).toEqual([]);
  await page.getByTestId("txt-text").fill("ABC\nD");
  await page.getByTestId("txt-size").fill("14");
  await page.getByTestId("txt-align").selectOption("center");
  await page.getByTestId("txt-apply").click();
  await expect.poll(() => content(page)).toBe("ABC\nD");
  let i = await info(page);
  expect(i.spec.align).toBe("center");
  expect(i.spec.runs[0].size).toBe(14);
  // styl zaznaczonego fragmentu
  // jednym krokiem: okno po zapisie jeszcze się przerysowuje i wymienia pole
  await page.evaluate(() => document.querySelector<HTMLTextAreaElement>('[data-testid="txt-text"]')!.setSelectionRange(1, 2));
  await page.getByTestId("txt-style").selectOption("Bold");
  await page.getByTestId("txt-apply").click();
  await expect.poll(async () => (await info(page)).spec.runs.length).toBe(3);
  i = await info(page);
  expect(i.spec.runs[1]).toMatchObject({ text: "B", font: { style: "Bold" } });
  // rozbicie na wiersze
  await page.getByTestId("txt-lines").click();
  await expect.poll(() => objects(page)).toBe(2);
  await page.getByTestId("txt-close").click();
  await expect(page.getByTestId("txt-dialog")).toBeHidden();
  // język angielski
  await lang(page, "en");
  await page.getByTestId("text-btn").click();
  await expect(page.getByTestId("txt-dialog")).toContainText("Line spacing");
  await page.getByTestId("txt-close").click();
});

test("req_05_013_refresh_does_not_swallow_a_click", async ({ page }) => {
  await run(page, "text.add", { text: "AB", x: 100, y: 100, font: "BurnTest", size: 7 });
  await expect.poll(() => objects(page)).toBe(1);
  await page.getByTestId("text-btn").click();
  await expect(page.getByTestId("txt-text")).toHaveValue("AB");
  await page.getByTestId("txt-text").fill("ABC");
  // odświeżenie okna między wciśnięciem a puszczeniem przycisku myszy
  await page.getByTestId("txt-apply").hover();
  await page.mouse.down();
  await lang(page, "en");
  await page.mouse.up();
  await expect.poll(() => content(page)).toBe("ABC");
  await expect(page.getByTestId("txt-apply")).toHaveText("Apply");
  await page.getByTestId("txt-close").click();
});
test("req_05_013_refresh_keeps_the_selection_in_a_field", async ({ page }) => {
  await run(page, "text.add", { text: "AB", x: 100, y: 100, font: "BurnTest", size: 7 });
  await expect.poll(() => objects(page)).toBe(1);
  await page.getByTestId("text-btn").click();
  await expect(page.getByTestId("txt-text")).toHaveValue("AB");
  await page.getByTestId("txt-size").fill("12");
  await page.getByTestId("txt-size").press("Control+a");
  await lang(page, "en");
  await expect(page.getByTestId("txt-apply")).toHaveText("Apply");
  // zaznaczona wartość jest zastępowana, a nie uzupełniana
  await page.keyboard.type("9");
  await expect(page.getByTestId("txt-size")).toHaveValue("9");
  await page.getByTestId("txt-close").click();
});

test("req_05_013_dialog_reports_a_missing_font", async ({ page }) => {
  await run(page, "text.add", { text: "AB", x: 100, y: 100, font: "BurnTest", size: 7 });
  await run(page, "font.folders", { remove: FONTS });
  await expect.poll(() => objects(page)).toBe(1);
  await page.getByTestId("text-btn").click();
  await expect(page.getByTestId("txt-missing")).toContainText("BurnTest");
  await page.getByTestId("txt-close").click();
});

test("req_04_079_text_on_path_from_selection", async ({ page }) => {
  await run(page, "shape.ellipse", { cx: 200, cy: 200, rx: 60, ry: 60 });
  await run(page, "text.add", { text: "ABCD", x: 20, y: 20, font: "BurnTest", size: 7 });
  await expect.poll(() => objects(page)).toBe(2);
  await run(page, "selection.set", { all: true }).catch(() => undefined);
  await page.keyboard.press("Control+a");
  await page.getByTestId("text-btn").click();
  await page.getByTestId("txt-on-path").click();
  await expect.poll(async () => (await info(page)).spec.flow.kind).toBe("path");
  await expect.poll(async () => (await bbox(page))[0]).toBeGreaterThan(130);
  await page.getByTestId("txt-detach").click();
  await expect.poll(async () => (await info(page)).spec.flow.kind).toBe("point");
  await page.getByTestId("txt-close").click();
});

test("req_03_050_font_manager", async ({ page }) => {
  await page.getByTestId("fonts-btn").click();
  await expect(page.getByTestId("fnt-dialog")).toBeVisible();
  await page.getByTestId("fnt-query").fill("burnt");
  const row = page.getByTestId("fnt-row-BurnTest");
  await expect(row).toBeVisible();
  await expect(page.locator('[data-testid^="fnt-row-"]')).toHaveCount(1);
  // próbka jest rysowana tym fontem
  await expect(row.locator("path")).toHaveAttribute("d", /M/);
  expect(await untitled(page, "fnt-dialog")).toEqual([]);
  await page.getByTestId("fnt-favorite-BurnTest").click();
  await expect(page.getByTestId("fnt-favorite-BurnTest")).toHaveAttribute("aria-pressed", "true");
  await page.getByTestId("fnt-query").fill("");
  await page.getByTestId("fnt-filter").selectOption("favorites");
  await expect(page.locator('[data-testid^="fnt-row-"]')).toHaveCount(1);
  // kategoria
  await row.click();
  await page.getByTestId("fnt-categories").fill("Szyldy, Drewno");
  await page.getByTestId("fnt-categories").press("Enter");
  await expect(page.getByTestId("fnt-filter")).toContainText("Szyldy");
  // ukrycie
  await page.getByTestId("fnt-filter").selectOption("all");
  await page.getByTestId("fnt-query").fill("burnt");
  await page.getByTestId("fnt-hide-BurnTest").click();
  await expect(row).toBeHidden();
  await page.getByTestId("fnt-filter").selectOption("hidden");
  await expect(row).toBeVisible();
  await page.getByTestId("fnt-close").click();
  await expect(page.getByTestId("fnt-dialog")).toBeHidden();
});

test("req_07_098_selection_as_test_sample", async ({ page }) => {
  await run(page, "text.add", { text: "AB", x: 300, y: 300, font: "BurnTest", size: 7 });
  await expect.poll(() => objects(page)).toBe(1);
  await page.getByTestId("tb-mattest").click();
  await page.getByTestId("mt-sample").check();
  await page.getByTestId("mt-create").click();
  await expect(page.getByTestId("mt-result")).toBeVisible();
  // dwa kontury liter w każdym polu zamiast jednego kwadratu
  const n = await bc<number>(page, async (b) => {
    const t = (await b.rpc.execute("test.list", {})).tests[0];
    return b.scene.objects.find((o: any) => o.id === t.id).polylines.length / t.cells.length;
  });
  expect(n).toBeGreaterThanOrEqual(2);
  await page.getByTestId("mt-close").click();
});

test("req_05_025_spelling_in_the_dialog", async ({ page }) => {
  const d = join(DIR, "slowniki");
  mkdirSync(d, { recursive: true });
  writeFileSync(join(d, "pl_PL.aff"), "SET UTF-8\nTRY óuż\n");
  writeFileSync(join(d, "pl_PL.dic"), "2\nlaser\nżółw\n");
  await run(page, "text.dictionaries", { folder: d, languages: ["pl_PL"] });
  await run(page, "text.add", { text: "laser żułw", x: 50, y: 50 });
  await expect.poll(() => objects(page)).toBe(1);
  await page.getByTestId("text-btn").click();
  await page.getByTestId("txt-spell").click();
  await expect(page.getByTestId("txt-spell-0")).toContainText("żułw");
  await page.getByTestId("txt-spell-0").getByRole("button", { name: "żółw" }).click();
  await expect(page.getByTestId("txt-text")).toHaveValue("laser żółw");
  await page.getByTestId("txt-close").click();
  await run(page, "text.dictionaries", { folder: null, languages: [] });
});
