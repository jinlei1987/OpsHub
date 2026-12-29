import { test, expect } from "@playwright/test";
test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    const updates: string[] = [];
    let cancel: () => void;
    Object.assign(window, {
      updates,
      isTauri: true,
      __TAURI_EVENT_PLUGIN_INTERNALS__: { unregisterListener: () => {} },
      __TAURI_INTERNALS__: {
        transformCallback: () => 1,
        unregisterCallback: () => {},
        invoke: async (cmd: string, args: any) => {
          if (cmd === "inventory")
            return {
              profiles: [],
              drivers: [],
              ops: { projects: [], assets: [], links: [] },
            };
          if (cmd === "plugin:event|listen") return 1;
          if (cmd.endsWith("_update")) updates.push(cmd);
          if (cmd === "check_update") {
            const mode = location.search;
            if (mode === "?offline") throw "检查更新超时";
            if (mode === "?current") return null;
            return { version: "1.0.0", notes: "改进连接体验" };
          }
          if (cmd === "install_update") {
            if (args.version !== "1.0.0") throw Error("版本不匹配");
            return new Promise((_, reject) => {
              cancel = () => reject("已取消下载");
            });
          }
          if (cmd === "cancel_update") cancel();
          return null;
        },
      },
    });
  });
});
test("只有手动检查和二次确认才下载，可以取消", async ({ page }) => {
  await page.goto("/");
  const check = page.getByTitle("检查更新");
  await expect(check).toBeVisible();
  const calls = () => page.evaluate(() => (window as any).updates);
  expect(await calls()).toEqual([]);
  await check.click();
  await expect(page.getByText("改进连接体验")).toBeVisible();
  await page.getByText("立即更新").click();
  expect(await calls()).toEqual(["check_update"]);
  await page.getByText("确认更新并重启").click();
  await page.getByText("取消下载").click();
  await expect(page.getByText("立即更新")).toBeVisible();
  expect(await calls()).toEqual([
    "check_update",
    "install_update",
    "cancel_update",
  ]);
});
test("最新正式版与检查失败显示不同状态", async ({ page }) => {
  for (const [mode, text] of [
    ["current", "已是最新正式版"],
    ["offline", "检查更新超时"],
  ]) {
    await page.goto("/?" + mode);
    await page.getByTitle("检查更新").click();
    await expect(page.getByText(text)).toBeVisible();
    await expect(page.getByText("立即更新")).toHaveCount(0);
  }
});
