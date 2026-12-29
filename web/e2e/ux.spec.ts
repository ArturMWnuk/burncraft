// Ergonomia okna: stale widoczne sterowanie laserem, zakładki paneli, okno plików
// zamiast wpisywania ścieżki, ochrona niezapisanej pracy, komunikaty o błędach.

import { expect, Page, test } from "@playwright/test";
import { bc, objects, resetDocument, showTab } from "./helpers";

async function disconnectAll(page: Page) {
  await bc(page, async (b) => {
    const l = await b.rpc.execute("machine.list", {});
    for (const n of l.connected) await b.rpc.execute("machine.disconnect", { device: n });
    await b.machine.reload();
  });
}

const rect = (page: Page, x = 20, y = 20, size = 30) =>
  bc(page, `async (b) => {
    await b.rpc.execute("shape.rect", { x: ${x}, y: ${y}, w: ${size}, h: ${size}, layer: 0 });
    await b.rpc.execute("layer.set", { index: 0, speed: 40, power_max: 20, passes: 1 });
    await b.refresh();
  }`);

const docs = (page: Page) => bc<{ name: string; path: string | null; dirty: boolean }[]>(page, (b) => b.scene.docs);

test.beforeEach(async ({ page }) => {
  await resetDocument(page);
  await disconnectAll(page);
  await bc(page, async (b) => {
    await b.rpc.execute("prefs.set", { key: "ui.lang", value: "pl" });
    await b.rpc.execute("prefs.set", { key: "ui.recent_files", value: null });
    await b.loadPrefs();
    b.commandLog = [];
  });
});

test.afterEach(async ({ page }) => {
  await disconnectAll(page);
});

test("req_03_033_start_and_stop_stay_visible_on_every_panel_tab", async ({ page }) => {
  await rect(page);
  for (const tab of ["project", "machine", "document"]) {
    await showTab(page, tab);
    for (const id of ["laser-start", "laser-stop", "laser-state"]) await expect(page.getByTestId(id)).toBeInViewport({ ratio: 1 });
  }
  // przewinięcie długiego panelu nie chowa sterowania
  await showTab(page, "machine");
  await page.locator("#panels").evaluate((el) => (el.scrollTop = el.scrollHeight));
  await expect(page.getByTestId("laser-stop")).toBeInViewport({ ratio: 1 });
});

test("req_03_033_laser_buttons_follow_device_state", async ({ page }) => {
  await rect(page);
  await showTab(page, "machine");
  // bez połączenia: ruch i start niedostępne, Stop zawsze dostępny
  for (const id of ["laser-start", "laser-frame", "laser-home", "jog-x-plus"]) await expect(page.getByTestId(id)).toBeDisabled();
  await expect(page.getByTestId("laser-stop")).toBeEnabled();
  await expect(page.getByTestId("laser-connect")).toBeVisible();
  await expect(page.getByTestId("laser-disconnect")).toBeHidden();
  await page.getByTestId("laser-device").selectOption("Symulator");
  await page.getByTestId("laser-connect").click();
  await expect(page.getByTestId("laser-state")).toHaveAttribute("data-state", "idle", { timeout: 15_000 });
  for (const id of ["laser-start", "laser-frame", "laser-home", "jog-x-plus"]) await expect(page.getByTestId(id)).toBeEnabled();
  await expect(page.getByTestId("laser-connect")).toBeHidden();
  await expect(page.getByTestId("laser-disconnect")).toBeVisible();
  // jeden przycisk naraz: Pauza w trakcie zadania, Wznów po wstrzymaniu
  await expect(page.getByTestId("laser-pause")).toBeDisabled();
  await expect(page.getByTestId("laser-resume")).toBeHidden();
  await page.getByTestId("laser-start").click();
  await expect(page.getByTestId("laser-state")).toHaveAttribute("data-job", "running", { timeout: 10_000 });
  await expect(page.getByTestId("laser-start")).toBeDisabled();
  await expect(page.getByTestId("jog-x-plus")).toBeDisabled();
  await page.getByTestId("laser-pause").click();
  await expect(page.getByTestId("laser-resume")).toBeVisible();
  await expect(page.getByTestId("laser-pause")).toBeHidden();
  await page.getByTestId("laser-stop").click();
  await expect(page.getByTestId("laser-state")).not.toHaveAttribute("data-job", /running|paused/, { timeout: 10_000 });
});

test("req_13_081_alarm_offers_unlock_next_to_start", async ({ page }) => {
  await showTab(page, "machine");
  await page.getByTestId("laser-device").selectOption("Symulator");
  await expect(page.getByTestId("laser-unlock")).toBeHidden();
  await page.getByTestId("laser-connect").click();
  await expect(page.getByTestId("laser-state")).toHaveAttribute("data-state", "idle", { timeout: 15_000 });
  // nieudane sondowanie: GRBL zgłasza ALARM:5
  await bc(page, (b) => b.rpc.execute("device.raw", { line: "G38.2 Z-5 F600" }).catch(() => undefined));
  await expect(page.getByTestId("laser-state")).toHaveAttribute("data-state", "alarm", { timeout: 10_000 });
  await expect(page.getByTestId("laser-start")).toBeDisabled();
  await expect(page.getByTestId("laser-unlock")).toHaveAttribute("data-command", "device.unlock");
  await page.getByTestId("laser-unlock").click();
  await expect(page.getByTestId("laser-state")).toHaveAttribute("data-state", "idle", { timeout: 10_000 });
  await expect(page.getByTestId("laser-unlock")).toBeHidden();
});

test("req_01_029_panel_tabs_switch_and_are_remembered", async ({ page }) => {
  const visible = async (ids: string[], hidden: string[]) => {
    for (const id of ids) await expect(page.getByTestId(`panel-${id}`)).toBeVisible();
    for (const id of hidden) await expect(page.getByTestId(`panel-${id}`)).toBeHidden();
  };
  await visible(["layers", "objects", "properties"], ["laser", "move", "console", "macros", "history", "notes"]);
  await expect(page.getByTestId("side-tab-machine")).toHaveAttribute("data-command", "panel.show");
  await page.getByTestId("side-tab-machine").click();
  await visible(["laser", "move", "console", "macros"], ["layers", "objects", "history"]);
  await expect(page.getByTestId("side-tab-machine")).toHaveAttribute("aria-selected", "true");
  expect(await bc(page, (b) => b.commandLog)).toContain("panel.show");
  await page.reload();
  await expect(page.locator("#status")).toHaveAttribute("data-connected", "true");
  await visible(["laser"], ["layers"]);
  await page.getByTestId("side-tab-document").click();
  await visible(["history", "notes"], ["laser", "layers"]);
  // kroki historii mają nazwy poleceń, nie ich identyfikatory
  await rect(page);
  await expect(page.getByTestId("history-0")).not.toContainText("shape.rect");
});

test("req_03_032_layer_speed_and_power_lead_to_settings_from_both_tabs", async ({ page }) => {
  await rect(page);
  await page.getByTestId("layer-0-settings").click();
  await expect(page.getByTestId("layer-dialog")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("layer-dialog")).toBeHidden();
  // podgląd otwarty przyciskiem też zamyka się klawiszem Esc
  await page.getByTestId("tb-preview").click();
  await expect(page.getByTestId("preview-dialog")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("preview-dialog")).toBeHidden();
  // zakładka Maszyna: co zostanie wypalone, z prędkością i mocą
  await showTab(page, "machine");
  const row = page.getByTestId("job-layer-0");
  await expect(row).toContainText("40 mm/s");
  await expect(row).toContainText("20%");
  await row.click();
  await expect(page.getByTestId("layer-dialog")).toBeVisible();
  await page.keyboard.press("Escape");
  await bc(page, (b) => b.rpc.execute("layer.set", { index: 0, output: false }));
  await expect(page.getByTestId("job-layer-0")).toBeHidden();
});

test("file_dialog_browses_folders_saves_and_reopens", async ({ page }) => {
  await rect(page);
  const name = `projekt-${Date.now()}`;
  await bc(page, `(b) => b.rpc.execute("file.save", { path: "test-results/ux-kotwica.bcraft" })`);
  await bc(page, async (b) => {
    await b.rpc.execute("document.new");
    await b.rpc.execute("shape.rect", { x: 5, y: 5, w: 10, h: 10 });
    await b.refresh();
  });
  // nowy dokument nie ma pliku: Ctrl+S pyta o miejsce i dopisuje rozszerzenie
  await page.locator("#canvas").focus();
  await page.keyboard.press("Control+s");
  const dlg = page.getByTestId("file-dialog");
  await expect(dlg).toBeVisible();
  await page.getByTestId("file-dir").fill("test-results");
  await page.getByTestId("file-dir").press("Enter");
  await expect(dlg.getByText("ux-kotwica.bcraft")).toBeVisible();
  await page.getByTestId("file-name").fill(name);
  await page.getByTestId("file-ok").click();
  await expect(dlg).toBeHidden();
  await expect.poll(async () => (await docs(page))[0].path ?? "").toContain(`${name}.bcraft`);
  expect((await docs(page))[0].dirty).toBe(false);
  // drugi zapis idzie do tego samego pliku bez pytania
  await bc(page, (b) => b.rpc.execute("shape.rect", { x: 50, y: 50, w: 10, h: 10 }));
  await expect.poll(async () => (await docs(page))[0].dirty).toBe(true);
  await page.getByTestId("tb-file.save").click();
  await expect.poll(async () => (await docs(page))[0].dirty).toBe(false);
  await expect(dlg).toBeHidden();
  // Ctrl+O: ostatnio używane i lista z folderu poprzedniego pliku; dwuklik otwiera
  await bc(page, async (b) => {
    await b.rpc.execute("document.new");
    await b.refresh();
  });
  await page.locator("#canvas").focus();
  await page.keyboard.press("Control+o");
  await expect(page.getByTestId("file-recent-0")).toContainText(name);
  await dlg.getByText(`${name}.bcraft`, { exact: true }).last().dblclick();
  await expect(dlg).toBeHidden();
  await expect.poll(() => objects(page)).toBe(2);
});

test("file_dialog_reports_errors_and_asks_before_overwriting", async ({ page }) => {
  await rect(page);
  await bc(page, `(b) => b.rpc.execute("file.save", { path: "test-results/ux-nadpisz.bcraft" })`);
  await page.getByTestId("tb-file.save_as").click();
  await page.getByTestId("file-dir").fill("test-results/nie-ma-takiego-folderu");
  await page.getByTestId("file-dir").press("Enter");
  await expect(page.getByTestId("file-error")).not.toBeEmpty();
  await page.getByTestId("file-dir").fill("test-results");
  await page.getByTestId("file-dir").press("Enter");
  await expect(page.getByTestId("file-error")).toBeEmpty();
  await page.getByTestId("file-name").fill("ux-nadpisz.bcraft");
  await page.getByTestId("file-ok").click();
  await expect(page.getByTestId("confirm-dialog")).toBeVisible();
  await page.getByTestId("confirm-no").click();
  await expect(page.getByTestId("file-dialog")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("file-dialog")).toBeHidden();
  // skróty aplikacji wracają po zamknięciu okna
  expect(await bc(page, (b) => b.modal)).toBe(false);
});

for (const enterFirst of [true, false]) test(`file_dialog_ignores_late_answer_${enterFirst ? "after" : "before"}_enter`, async ({ page }) => {
  // pierwsze wczytanie folderu trwa długo; użytkownik zdążył już wpisać inny
  await bc(page, (b) => {
    const call = b.rpc.call.bind(b.rpc);
    let first = true;
    b.rpc.call = async (m: string, p: unknown) => {
      const slow = m === "gui.browse" && first;
      if (slow) first = false;
      const r = await call(m, p);
      if (slow) await new Promise((ok) => setTimeout(ok, 1500));
      return r;
    };
  });
  await page.getByTestId("tb-file.open").click();
  await page.getByTestId("file-dir").fill("test-results/nie-ma-takiego-folderu");
  if (!enterFirst) await page.waitForTimeout(2000);
  await page.getByTestId("file-dir").press("Enter");
  await expect(page.getByTestId("file-error")).not.toBeEmpty();
  if (enterFirst) await page.waitForTimeout(2000);
  await expect(page.getByTestId("file-error")).not.toBeEmpty();
  await expect(page.getByTestId("file-dir")).toHaveValue("test-results/nie-ma-takiego-folderu");
  await page.keyboard.press("Escape");
});

test("new_and_open_never_discard_unsaved_work", async ({ page }) => {
  await rect(page);
  await bc(page, `(b) => b.rpc.execute("file.save", { path: "test-results/ux-otworz.bcraft" })`);
  await bc(page, (b) => b.rpc.execute("shape.rect", { x: 90, y: 90, w: 10, h: 10 }));
  await expect.poll(async () => (await docs(page))[0].dirty).toBe(true);
  // Nowy i Ctrl+N: nowa zakładka, praca zostaje w poprzedniej
  await page.getByTestId("tb-new").click();
  await expect.poll(async () => (await docs(page)).length).toBe(2);
  await expect.poll(() => objects(page)).toBe(0);
  await page.getByTestId("tab-0").locator(".tab-name").click();
  await expect.poll(() => objects(page)).toBe(2);
  // Otwórz przy niezapisanych zmianach: też nowa zakładka
  await page.getByTestId("tb-file.open").click();
  await page.getByTestId("file-dir").fill("test-results");
  await page.getByTestId("file-dir").press("Enter");
  await page.getByTestId("file-name").fill("ux-otworz.bcraft");
  await page.getByTestId("file-name").press("Enter");
  await expect.poll(async () => (await docs(page)).length).toBe(3);
  await expect.poll(() => objects(page)).toBe(1);
  expect((await docs(page))[0].dirty).toBe(true);
  // zamknięcie zakładki ze zmianami: pytanie w oknie programu
  await page.getByTestId("tab-0").locator(".tab-close").click();
  await expect(page.getByTestId("confirm-dialog")).toBeVisible();
  await page.getByTestId("confirm-no").click();
  expect((await docs(page)).length).toBe(3);
  await page.getByTestId("tab-0").locator(".tab-close").click();
  await page.getByTestId("confirm-yes").click();
  await expect.poll(async () => (await docs(page)).length).toBe(2);
});

test("command_error_is_shown_as_notice_and_can_be_dismissed", async ({ page }) => {
  await bc(page, (b) => b.run("file.open", { path: "nie/ma/takiego.bcraft" }));
  const toast = page.getByTestId("notice");
  await expect(toast).toBeVisible();
  await expect(toast).toHaveAttribute("role", "alert");
  await expect(toast).toContainText("Otwórz");
  await page.getByTestId("notice-close").click();
  await expect(toast).toBeHidden();
});

test("toolbar_buttons_have_icons_and_distinct_hints", async ({ page }) => {
  await rect(page);
  const r = await page.evaluate(() => {
    const btns = [...document.querySelectorAll<HTMLButtonElement>("[role=toolbar][data-testid^=toolbar-] button:not(.grip):not(.tb-menu)")]
      .filter((b) => !b.closest(".anchor"));
    const titles = btns.map((b) => b.title);
    return {
      count: btns.length,
      noIcon: btns.filter((b) => !b.querySelector("svg.icon")).map((b) => b.dataset.testid ?? b.title),
      repeated: titles.filter((x, i) => titles.indexOf(x) !== i),
    };
  });
  expect(r.count).toBeGreaterThan(40);
  expect(r.noIcon).toEqual([]);
  expect(r.repeated).toEqual([]);
});

test("file_dialog_name_waits_for_the_typed_folder", async ({ page }) => {
  await rect(page);
  await bc(page, `(b) => b.rpc.execute("file.save", { path: "test-results/ux-czeka.bcraft" })`);
  // wolny dysk: lista folderu przychodzi po zatwierdzeniu nazwy
  await bc(page, (b) => {
    const call = b.rpc.call.bind(b.rpc);
    b.rpc.call = async (m: string, p: any) => {
      if (m === "gui.browse" && p.dir === "test-results") await new Promise((r) => setTimeout(r, 700));
      return call(m, p);
    };
  });
  await page.getByTestId("tb-file.open").click();
  await expect(page.getByTestId("file-dir")).not.toHaveValue("");
  await page.getByTestId("file-dir").fill("test-results");
  await page.getByTestId("file-dir").press("Enter");
  await page.getByTestId("file-name").fill("ux-czeka.bcraft");
  await page.getByTestId("file-name").press("Enter");
  await expect(page.getByTestId("file-dialog")).toBeHidden();
  await expect.poll(() => objects(page)).toBe(1);
  await expect(page.getByTestId("notice")).toBeHidden();
  // folder, którego nie ma: nazwa nie trafia do poprzedniego folderu
  await page.getByTestId("tb-file.open").click();
  await expect(page.getByTestId("file-dir")).not.toHaveValue("");
  await page.getByTestId("file-dir").fill("nie/ma/takiego");
  await page.getByTestId("file-dir").press("Enter");
  await page.getByTestId("file-name").fill("ux-czeka.bcraft");
  await page.getByTestId("file-name").press("Enter");
  await expect(page.getByTestId("file-error")).not.toHaveText("");
  await expect(page.getByTestId("file-dialog")).toBeVisible();
  await page.getByTestId("file-cancel").click();
});
