import { expect, test } from "@playwright/test";
test("备份默认使用 JDBC，恢复先预览，改变口令后重新核验", async ({ page }) => {
  await page.addInitScript(() => {
    const profile = {
      kind: "postgres",
      database: "shop",
      name: "备份测试库",
      port: 5432,
      username: "developer",
      host: "127.0.0.1",
      env: "dev",
    };
    const calls: string[] = [];
    let schedule: null | object = null;
    Object.assign(window, {
      isTauri: true,
      calls,
      __TAURI_INTERNALS__: {
        transformCallback: () => 1,
        invoke: async (cmd: string, args: any) => {
          if (cmd === "inventory")
            return {
              profiles: [{ id: "pg", remembered: true, profile }],
              drivers: ["postgres"],
            };
          if (cmd === "execute")
            return { objects: ["public.orders"], views: [], version: "dev" };
          if (cmd === "backup_history")
            return args.action === "list"
              ? Array.from({ length: 8 }, (_, n) => ({
                  name: "sample" + n + ".opsbak",
                  scheduled: true,
                  uid: String(n),
                  size: 100,
                  time: 1,
                }))
              : null;
          if (cmd === "backup_schedule") {
            if (args.id !== "pg") throw "错误目标";
            if (args.action === "save") {
              if (args.passphrase !== "fixture-key") throw "口令无效";
              schedule = {
                hours: args.hours,
                directory: "fixture-dir",
                next: 123456,
              };
            }
            if (args.action === "stop") schedule = null;
            return schedule;
          }
          if (cmd === "database_backup") {
            const { action, tables, token, password } = args.request;
            calls.push(action);
            if (action === "backup" && tables[0] !== "public.orders")
              throw Error("未选表");
            if (action === "restore" && (!password || token !== "approved"))
              throw Error("缺少校验");
            return {
              tables: ["public.orders"],
              mode: "both",
              database: "shop",
              rows: 43,
              created: Date.now(),
              token: "approved",
            };
          }
        },
      },
    });
  });
  await page.goto("/");
  const right = { button: "right" as const };
  const db = page.getByTitle("备份测试库", { exact: true });
  const context = (name: string) =>
    page.locator(".context-actions .ant-menu-item").filter({ hasText: name });
  await db.click(right);
  await context("新建查询").click();
  await page.getByTitle("预览 public.orders").click(right);
  await context("备份此表").click();
  const modal = page.getByRole("dialog");
  await expect(modal).toContainText("JDBC · 内置");
  await expect(modal).toContainText("public.orders");
  await modal.getByPlaceholder("至少 8 个字符").fill("fixture-key");
  const save = modal.getByText("选择位置并备份");
  await expect(save).toBeDisabled();
  await modal.getByPlaceholder("再输入一次").fill("fixture-key");
  await save.click();
  await expect(modal).toContainText("备份已保存");
  await modal.getByRole("button", { name: /关\s*闭/ }).click();
  await expect(modal).toBeHidden();
  await db.click(right);
  await context("备份与恢复").click();
  await modal.getByText("定时计划").click();
  await modal.locator("summary").filter({ hasText: "备份记录" }).click();
  await expect(modal.getByText("清理", { exact: true })).toHaveCount(1);
  await modal.getByText("校验", { exact: true }).first().click();
  await expect(page.locator(".ant-message")).toContainText("SHA-256");
  await modal.locator("summary").filter({ hasText: "备份记录" }).click();
  await modal.getByPlaceholder("至少 8 个字符").fill("fixture-key");
  const start = modal.getByText("选择目录并启用计划");
  await expect(start).toBeDisabled();
  await modal.getByPlaceholder("再输入一次").fill("fixture-key");
  await start.click();
  await expect(modal).toContainText("fixture-dir");
  await expect(modal.getByPlaceholder("至少 8 个字符")).toHaveValue("");
  await modal.getByText("停用计划").click();
  await expect(modal).not.toContainText("fixture-dir");
  await modal.getByText("恢复", { exact: true }).click();
  await modal.getByPlaceholder("至少 8 个字符").fill("fixture-key");
  await modal.getByText("选择备份并预览").click();
  await expect(modal.getByText("确认恢复")).toBeDisabled();
  await modal.getByPlaceholder("至少 8 个字符").fill("fixture-key2");
  await expect(modal.getByText("确认恢复")).toHaveCount(0);
  await modal.getByText("选择备份并预览").click();
  await modal.getByPlaceholder("重新验证后将再次确认目标").fill("fixture");
  await modal.getByText("确认恢复", { exact: true }).click();
  await expect(modal).toContainText("恢复完成");
  expect(await page.evaluate(() => (window as any).calls)).toEqual([
    "list",
    "backup",
    "preview",
    "preview",
    "restore",
  ]);
});
