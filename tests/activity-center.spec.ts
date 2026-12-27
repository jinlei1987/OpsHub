import { test, expect } from "@playwright/test";
test("全局搜索只打开工作区，任务中心可筛选", async ({ page }) => {
  await page.goto("/");
  await page.keyboard.press("Meta+k");
  const modal = page.getByRole("dialog");
  await expect(modal).toContainText("全局搜索");
  await modal.locator("input").fill("customers");
  await expect(modal.locator(".rows button").first()).toContainText(
    "customers",
  );
  await modal.locator("input").press("Enter");
  await expect(modal).toHaveCount(0);
  await page.getByRole("button", { name: "任务中心" }).click();
  await modal.getByText("只看进行中").click();
  await expect(modal).toContainText("暂无任务");
});
test("凭据逐项重试不重复解锁，Redis 子库使用独立 ID", async ({ page }) => {
  await page.addInitScript(() => {
    const calls: string[] = [];
    Object.assign(window, {
      isTauri: true,
      calls,
      __TAURI_INTERNALS__: {
        invoke: async (cmd: string, a: any) => {
          if (cmd === "inventory")
            return {
              unlocked: [""],
              profiles: [
                {
                  id: "cache",
                  remembered: true,
                  profile: {
                    kind: "redis",
                    name: "演练缓存",
                    database: "0",
                    host: "example.invalid",
                    port: 6379,
                    env: "local",
                    username: "",
                  },
                },
              ],
              drivers: ["redis"],
            };
          if (cmd === "project_status")
            return { configured: true, unlocked: true, legacyCount: 2 };
          if (cmd === "project_import_legacy") {
            calls.push(a.only || "all");
            return a.only
              ? [{ id: a.only, label: "演练缓存", status: "已导入" }]
              : [
                  { id: "old", label: "旧主机", status: "已导入" },
                  { id: "cache", label: "演练缓存", status: "授权失败" },
                ];
          }
          if (cmd === "execute") {
            calls.push(a.id);
            return {
              version: "Redis",
              databases: ["0", "1"],
              redisCounts: { "0": 4, "1": 1 },
              objects: a.id === "cache" ? ["first"] : ["second"],
            };
          }
        },
      },
    });
  });
  await page.goto("/");
  await page.getByTitle("演练缓存", { exact: true }).click();
  await page.getByRole("button", { name: "一键导入" }).click();
  const modal = page.getByRole("dialog");
  await expect(modal).toContainText("授权失败");
  await modal.getByRole("button", { name: /重\s*试/ }).click();
  await expect(modal).toContainText("2 / 2");
  await modal.locator(".ant-btn-primary").click();
  await page.getByText("DB1 · 1 Key", { exact: true }).click();
  await expect
    .poll(() => page.evaluate(() => (window as any).calls))
    .toEqual(["all", "cache", "cache", "cache/1"]);
  await page.getByRole("button", { name: "任务中心" }).click();
  await expect(modal).toContainText("凭据迁移");
  await expect(modal).toContainText("有失败项");
  await expect(modal).toContainText("已完成");
});

test("视图和用户变更都必须先预览，取消不发起写请求", async ({ page }) => {
  await page.addInitScript(() => {
    Object.assign(window, {
      isTauri: true,
      changes: [],
      __TAURI_INTERNALS__: {
        invoke: async (cmd: string, a: any) => {
          if (cmd === "inventory")
            return {
              profiles: [
                {
                  id: "db",
                  profile: {
                    name: "演练数据库",
                    kind: "postgres",
                    host: "db.invalid",
                    database: "sample",
                    env: "prod",
                    port: 5432,
                    username: "fixture",
                  },
                },
              ],
              drivers: ["postgres"],
            };
          if (cmd === "execute" && a.action === "catalog")
            return {
              version: "pg",
              databases: ["sample"],
              objects: [],
              views: [],
              schema: "public",
            };
          if (cmd === "database_admin") {
            if (a.action === "admin_info")
              return {
                deps: ["public.latest → public.orders"],
                body: "SELECT id FROM orders",
              };
            (window as any).changes.push(a.action);
          }
        },
      },
    });
  });
  await page.goto("/");
  await page.getByTitle("演练数据库", { exact: true }).click();
  await page.getByText("数据库工具", { exact: true }).click();
  await page.getByRole("button", { name: "视图设计" }).click();
  const admin = page.locator(".admin");
  await admin.locator("select").selectOption("replace");
  await admin.locator("input").fill("latest");
  await admin.getByText("读取定义和依赖").click();
  await expect(admin).toContainText("public.latest → public.orders");
  await admin.locator("textarea").fill("SELECT id, name FROM orders");
  await admin.getByText("预览并确认").click();
  const confirm = page.locator(".ant-modal-confirm");
  await expect(confirm).toContainText("CREATE OR REPLACE VIEW");
  await confirm.locator(".ant-btn-default").click();
  await expect(confirm).toHaveCount(0);
  await page.getByRole("button", { name: "账号管理" }).click();
  await admin.locator("select").selectOption("password");
  await admin.locator("input").first().fill("demo");
  await admin.locator("input[type=password]").fill("dummy-value");
  await admin.getByText("预览并确认").click();
  await expect(confirm).toContainText("重设密码");
  await expect(confirm).not.toContainText("dummy-value");
  await confirm.locator(".ant-btn-default").click();
  expect(await page.evaluate(() => (window as any).changes)).toEqual([]);
});
