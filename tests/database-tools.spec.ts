import { test, expect } from "@playwright/test";
test("全库对象搜索、结果对比、外键跳转与取消授权", async ({ page }) => {
  await page.addInitScript(() => {
    let count = 0;
    Object.assign(window, {
      isTauri: true,
      requests: [],
      __TAURI_INTERNALS__: {
        invoke: async (cmd: string, a: any) => {
          if (cmd === "inventory")
            return {
              profiles: [
                {
                  id: "pg",
                  profile: {
                    kind: "postgres",
                    name: "演示数据库",
                    database: "main",
                    env: "dev",
                    username: "test",
                    host: "localhost",
                    port: 5432,
                  },
                },
              ],
              drivers: ["postgres"],
            };
          if (cmd === "project_status")
            return { configured: true, unlocked: true };
          if (cmd === "database_admin") (window as any).requests.push(cmd);
          if (cmd !== "execute") return;
          if (a.action === "catalog")
            return {
              database: "main",
              databases: ["main", "shop"],
              schema: "public",
              schemas: ["public"],
              objects: ["public.items"],
              views: [],
              version: "test",
            };
          if (a.action === "directory")
            return {
              rows: [
                [
                  "public",
                  "items",
                  "BASE TABLE",
                  "",
                  "pid",
                  "int",
                  "YES",
                  "所属分类",
                ],
                [
                  "public",
                  "category",
                  "BASE TABLE",
                  "",
                  "id",
                  "int",
                  "NO",
                  "编号",
                ],
              ],
            };
          if (a.action === "capacity")
            return { rows: [["items", "1024", "512"]] };
          if (a.action === "schema_snapshot")
            return {
              rows: [
                [
                  "items",
                  "value",
                  a.id === "pg" ? "bigint" : "integer",
                  "YES",
                  "0",
                  "",
                  "",
                  "",
                  "",
                ],
              ],
            };
          if (a.action === "relations")
            return {
              rows: [
                [
                  "public",
                  "items",
                  "pid",
                  "public",
                  "category",
                  "id",
                  "items_fk",
                ],
              ],
            };
          if (a.action === "grants")
            return { accounts: [["demo", "", "可登录", ""]], direct: [] };
          return {
            columns: ["id", "city"],
            rows: count++
              ? [
                  ["1", "杭州"],
                  ["3", "广州"],
                ]
              : [
                  ["1", "北京"],
                  ["2", "上海"],
                ],
          };
        },
      },
    });
  });
  await page.goto("/");
  await page.getByTitle("演示数据库", { exact: true }).click();
  await expect(page.locator(".picker")).toContainText("演示数据库");
  const run = page.getByRole("button", { name: /^运行 / }).first();
  await run.click();
  await expect(page.getByText("北京", { exact: true }).first()).toBeVisible();
  await page.getByText("新建查询", { exact: true }).first().click();
  await run.click();
  await expect(page.getByText("杭州", { exact: true }).first()).toBeVisible();
  await page.getByText("数据库工具", { exact: true }).click();
  const area = page.locator(".toolbox");
  await area.getByLabel("搜索范围").selectOption("");
  await area.getByText("搜索", { exact: true }).click();
  await expect(area.locator("tbody tr")).toHaveCount(4);
  await area.getByText("结果对比", { exact: true }).click();
  await area.locator(".ant-select").last().click();
  await page
    .locator(".ant-select-item-option-content:visible")
    .filter({ hasText: /^id$/ })
    .first()
    .click();
  await area.getByText(/仅对比当前已加载/).click();
  await expect(area).toContainText("修改 1 行");
  await expect(area).toContainText("删除 1 行");
  await expect(area).toContainText("新增 1 行");
  await area.getByText("容量分析", { exact: true }).click();
  await area.getByText("采样", { exact: true }).click();
  await expect(area.locator(".review tbody")).toContainText("items");
  await area.getByText("结构同步", { exact: true }).click();
  await area.locator(".review select").selectOption({ index: 1 });
  await area.getByText("比较字段", { exact: true }).click();
  await area.locator(".review input[type=checkbox]").first().check();
  await expect(area.locator(".review pre")).toContainText("ALTER COLUMN");
  await area.getByText("数据字典与 ER 图").click();
  await area.locator(".edge button").last().click();
  await expect(area).toContainText("数据字典 · category");
  await area.getByText("用户与权限").click();
  await area.locator(".ant-select").last().click();
  await page
    .locator(".ant-select-item-option-content:visible")
    .filter({ hasText: "demo" })
    .click();
  await area.getByText("授予 SELECT", { exact: true }).click();
  await page.locator(".ant-modal-confirm .ant-btn-default").click();
  expect(await page.evaluate(() => (window as any).requests)).toEqual([]);
});

test("筛选方案复用、按外键值打开记录并返回来源", async ({ page }) => {
  await page.addInitScript(() => {
    Object.assign(window, {
      isTauri: true,
      requests: [],
      __TAURI_INTERNALS__: {
        invoke: async (cmd: string, a: any) => {
          if (cmd === "inventory")
            return {
              profiles: [
                {
                  id: "pg",
                  profile: {
                    kind: "postgres",
                    name: "演示数据库",
                    database: "main",
                    env: "dev",
                    username: "test",
                    host: "localhost",
                    port: 5432,
                  },
                },
              ],
              unlocked: [""],
              drivers: ["postgres"],
            };
          if (cmd === "project_status")
            return { configured: true, unlocked: true };
          if (cmd === "workspace_snapshot") {
            if (a.content === null) return sessionStorage.getItem("fixture");
            sessionStorage.setItem("fixture", a.content);
            return;
          }
          if (cmd !== "execute") return;
          if (a.action === "catalog")
            return {
              database: "main",
              databases: ["main", "shop"],
              schema: "public",
              schemas: ["public"],
              objects: ["public.items", "public.category"],
              paging: true,
              views: [],
              version: "test",
            };
          if (a.action === "browse") {
            const q = JSON.parse(a.text);
            (window as any).requests.push(q);
            return {
              object: q.object,
              columns: [q.object === "public.items" ? "pid" : "id"],
              rows: [["42"]],
              more: false,
              stable: true,
            };
          }
          if (a.action === "relations")
            return {
              rows: [
                [
                  "public",
                  "items",
                  "pid",
                  "public",
                  "category",
                  "id",
                  "items_fk",
                ],
              ],
            };
          return {};
        },
      },
    });
  });
  await page.goto("/");
  await page.getByTitle("演示数据库", { exact: true }).click();
  await page.getByTitle("预览 public.items").click();
  await page.getByText("筛选方案", { exact: true }).click();
  await page.getByPlaceholder("方案名称").fill("每日检查");
  await page.getByText("保存当前方案").click();
  await page.getByText(/每日检查 · 0/).click();
  await page.locator(".cell-value").first().click({ button: "right" });
  await page.getByText("查看关联记录").click();
  await expect(page.getByText("返回来源")).toBeVisible();
  await expect
    .poll(() => page.evaluate(() => (window as any).requests.at(-1)))
    .toMatchObject({
      object: "public.category",
      filters: [{ col: "id", op: "=", value: "42" }],
    });
  await page.getByText("筛选方案", { exact: true }).click();
  await page.getByPlaceholder("方案名称").fill("已关联记录");
  await page.getByText("保存当前方案").click();
  await page.getByText(/已关联记录 · 1/).click();
  await page.locator(".cell-value").first().click({ button: "right" });
  await page.getByText("查看引用此行的子表记录").click();
  await expect
    .poll(() => page.evaluate(() => (window as any).requests.at(-1)))
    .toMatchObject({
      object: "public.items",
      filters: [{ col: "pid", op: "=", value: "42" }],
    });
  await page.getByText("返回来源").click();

  await page.getByText("返回来源").click();
  await expect(page.getByText("返回来源")).toHaveCount(0);
  await expect
    .poll(() =>
      page.evaluate(
        () =>
          JSON.parse(sessionStorage.getItem("fixture") || "{}").presets?.length,
      ),
    )
    .toBe(2);
  await page.reload();
  await page.getByTitle("演示数据库", { exact: true }).click();
  await page.getByTitle("预览 public.items").click();
  await page.getByText("筛选方案", { exact: true }).click();
  await expect(page.getByText(/每日检查 · 0/)).toBeVisible();
});
