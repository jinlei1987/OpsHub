import { test, expect } from "@playwright/test";

test("Oracle 对象可按名称搜索，区分同名包与包体，只在点击时读取定义", async ({
  page,
}) => {
  await page.addInitScript(() => {
    Object.assign(window, {
      isTauri: true,
      __TAURI_EVENT_PLUGIN_INTERNALS__: { unregisterListener: () => {} },
      __TAURI_INTERNALS__: {
        transformCallback: () => 1,
        unregisterCallback: () => {},
        invoke: async (cmd: string, args: any) => {
          if (cmd === "inventory")
            return {
              profiles: [
                {
                  id: "ora",
                  profile: {
                    kind: "oracle",
                    name: "测试实例",
                    env: "local",
                    database: "orcl",
                    readOnly: true,
                  },
                },
              ],
              drivers: ["oracle"],
            };
          if (cmd === "execute" && args.action === "catalog")
            return {
              objects: ["ORDERS"],
              views: [],
              version: "test",
              oracleObjects: {
                PACKAGE: ["PKG_DEMO"],
                "PACKAGE BODY": ["PKG_DEMO"],
                SEQUENCE: [],
                INDEX: ["IDX_1"],
              },
            };
          if (cmd === "execute" && args.action === "programs") {
            const req = JSON.parse(args.text);
            return { ddl: "CREATE " + req.kind + " " + req.id };
          }
          if (cmd === "plugin:event|listen") return 1;
        },
      },
    });
  });
  await page.goto("/");
  await page.getByTitle("测试实例", { exact: true }).click();
  const branch = (name: string) =>
    page.locator(".branch").filter({ hasText: name }).first();
  await expect(branch("索引")).toContainText("1");
  await branch("序列").click();
  await expect(page.getByText("暂无可见序列")).toBeVisible();
  await page.getByLabel("搜索连接或对象").fill("pkg_demo");
  await expect(branch("索引")).toBeHidden();
  await branch("包体").click();
  await page.getByTitle("PKG_DEMO", { exact: true }).click();
  await expect(page.locator(".program-body")).toHaveText(
    "CREATE PACKAGE BODY PKG_DEMO",
  );
});

test("示例表和视图各有图标，重命名、关闭和恢复标签保留类型", async ({
  page,
}) => {
  await page.goto("/");
  await expect(page.locator(".tree")).not.toContainText("示例查询");
  const branch = (kind: string) =>
    page.locator('.branch[data-object-kind="' + kind + '"]');
  await expect(branch("table")).toHaveText("表 4");
  await expect(branch("view")).toHaveText("视图 2");
  const tab = page.locator(".tab.active");
  const eye = page.getByTitle("预览 shipments", { exact: true });
  await expect(eye.locator(".lucide-eye")).toBeVisible();
  await branch("table").click();
  await expect(eye).toBeVisible();
  await expect(page.getByTitle("预览 products")).toBeHidden();
  await branch("table").click();
  await page.getByTitle("预览 products").click();
  await expect(tab).toHaveAttribute("data-object-kind", "table");
  await expect(tab.locator("svg").first()).toHaveClass(/lucide-table/);
  await eye.click();
  await expect(tab.locator(".lucide-eye")).toBeVisible();
  await expect(tab).toHaveAttribute("title", /视图数据/);
  await page.mouse.move(1, 1);
  await page.screenshot({
    animations: "disabled",
    path: ".test-results/object-tabs.png",
  });
  await page.getByTitle("标签页操作").click();
  await page.getByText("重命名标签", { exact: true }).click();
  await page.locator(".ant-modal .tab-input").fill("发货清单");
  await page.keyboard.press("Enter");
  await expect(page.locator(".ant-modal-wrap:visible")).toHaveCount(0);
  await expect(tab.locator(".lucide-eye")).toBeVisible();
  await tab.locator(".close").click();
  await page.keyboard.press("ControlOrMeta+Shift+t");
  await expect(tab).toContainText("发货清单");
  await expect(tab.locator(".lucide-eye")).toBeVisible();
  await page.getByLabel("搜索连接或对象").fill("ship");
  await expect(branch("view")).toHaveText("视图 1");
  await expect(branch("table")).toBeHidden();
});

test("JDBC 表和视图独立分页，视图只读，其他对象单列", async ({ page }) => {
  await page.addInitScript(() => {
    const names = (prefix: string) =>
      Array.from({ length: 201 }, (_, i) => prefix + String(i + 1));
    const views = names("v_");
    const catalog = {
      objects: [...names("t_"), ...views, "external"],
      views,
      otherObjects: ["external"],
      version: "test",
      paging: true,
    };
    Object.assign(window, {
      isTauri: true,
      __TAURI_EVENT_PLUGIN_INTERNALS__: { unregisterListener: () => {} },
      __TAURI_INTERNALS__: {
        transformCallback: () => 1,
        unregisterCallback: () => {},
        invoke: async (cmd: string, args: any) => {
          if (cmd === "inventory")
            return {
              profiles: [
                {
                  id: "local-1",
                  profile: {
                    kind: "mysql",
                    name: "示例订单库",
                    env: "local",
                    database: "demo",
                  },
                },
              ],
              drivers: ["mysql"],
            };
          if (cmd === "execute" && args.action === "catalog") return catalog;
          if (cmd === "execute")
            return { columns: ["id"], rows: [["1"]], more: false };
          if (cmd === "plugin:event|listen") return 1;
        },
      },
    });
  });
  await page.goto("/");
  await page.getByTitle("示例订单库", { exact: true }).click();
  const tree = page.locator(".tree");
  const items = (k: string) =>
    tree
      .locator('.objects[data-object-kind="' + k + '"]')
      .first()
      .locator("button[title]");
  await expect(items("table")).toHaveCount(200);
  await expect(items("view")).toHaveCount(200);
  await expect(items("other")).toHaveCount(1);
  await page.getByText("加载更多视图…").click();
  await expect(items("table")).toHaveCount(200);
  await expect(items("view")).toHaveCount(201);
  await page.getByText("加载更多表…").click();
  await expect(items("table")).toHaveCount(201);
  await page.getByTitle("预览 t_201", { exact: true }).click();
  await expect(page.locator(".data-title")).toHaveText("表数据");
  await page.getByTitle("预览 v_201", { exact: true }).click();
  await expect(page.locator(".data-title")).toHaveText("视图数据");
  await expect(page.locator(".tab.active .lucide-eye")).toBeVisible();
  await expect(page.locator(".resultbar").getByText("设计表")).toHaveCount(0);
  await page.getByTitle("预览 external", { exact: true }).click();
  await expect(page.locator(".data-title")).toHaveText("对象数据");
});
