import { test, expect } from "@playwright/test";
test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    const chunks: string[] = [],
      calls: string[] = [];
    Object.assign(window, {
      chunks,
      calls,
      isTauri: true,
      __TAURI_INTERNALS__: {
        invoke: async (cmd: string, a: any) => {
          if (cmd === "inventory")
            return {
              profiles: ["甲", "乙"].map((id) => ({
                id,
                profile: {
                  name: id + "库",
                  host: "localhost",
                  database: "sample",
                  kind: "postgres",
                  env: "dev",
                  username: "tester",
                  port: 5432,
                },
              })),
              drivers: ["postgres"],
              unlocked: [""],
            };
          if (cmd === "execute" && a.action === "catalog")
            return {
              objects: ["sales"],
              views: [],
              paging: true,
              version: "test",
            };
          if (cmd === "execute" && a.action === "describe")
            return {
              object: "sales",
              design: true,
              schemaVersion: "version",
              definitions: [
                {
                  name: "sku",
                  type: "VARCHAR",
                  length: 12,
                  primary: true,
                  nullable: false,
                  defaultMode: "none",
                },
              ],
            };
          if (cmd === "workspace_snapshot") {
            if (a.content === null) return sessionStorage.getItem("fixture");
            sessionStorage.setItem("fixture", a.content);
            return;
          }
          if (cmd === "sql_session") {
            const action = a.request.action;
            calls.push(action);
            const start =
              action === "stream"
                ? 0
                : calls.filter((x) => x === "next").length * 500;
            return {
              columns: ["id", "token"],
              rows: Array.from({ length: start === 1000 ? 1 : 500 }, (_, i) => [
                String(start + i),
                "sensitive",
              ]),
              more: start < 1000,
            };
          }
          if (cmd === "xlsx_stream") {
            if (a.action === "append")
              chunks.push(...a.sheet.rows.map((r: string[]) => r.join(":")));
            if (a.action === "finish") chunks.push("done");
            return "fixture";
          }
          if (cmd === "csv_stream") {
            if (a.action === "append") chunks.push(a.text);
            if (a.action === "finish") chunks.push("done");
            return "fixture";
          }
          if (cmd === "execute" && a.action === "browse")
            return {
              stable: true,
              object: "sales",
              columns: ["id", "title"],
              fields: [
                { name: "id", type: "int", primary: true },
                { name: "title", type: "text", editable: true },
              ],
              versions: ["a".repeat(64)],
              rows: [["1", a.id]],
            };
          if (cmd === "edit_preview") {
            calls.push(a.change.kind);
            return { token: "test", sql: "UPDATE sales", old: ["乙"] };
          }
          if (cmd === "edit_apply") calls.push("write");
        },
      },
    });
  });
  await page.goto("/");
});
test("点击不置顶，拖动后重启保持，恢复草稿不执行", async ({ page }) => {
  const a = page.getByTitle("甲库", { exact: true }),
    b = page.getByTitle("乙库", { exact: true });
  const order = () =>
    page
      .locator(".node-name")
      .evaluateAll((nodes) =>
        nodes.map((n) => n.title).filter((t) => t === "甲库" || t === "乙库"),
      );
  await b.click();
  expect(await order()).toEqual(["甲库", "乙库"]);
  await b.dragTo(a);
  await expect.poll(order).toEqual(["乙库", "甲库"]);
  await expect
    .poll(() => page.evaluate(() => sessionStorage.getItem("fixture")))
    .toContain("乙库");
  await page.reload();
  await expect.poll(order).toEqual(["乙库", "甲库"]);
  await expect(page.locator(".picker")).toContainText("乙库");
  expect(await page.evaluate(() => (window as any).calls)).toEqual([]);
});
test("连续读到第 501 行后完整导出，不重跑也不跳行", async ({ page }) => {
  await page.getByTitle("甲库", { exact: true }).click();
  await page
    .getByRole("button", { name: /^运行 / })
    .first()
    .click();
  await expect(page.getByText("继续加载", { exact: true })).toBeVisible();
  await page.getByLabel("每页行数").selectOption("500");
  await page.getByTitle("下一页", { exact: true }).click();
  await expect(page.locator("footer.pages")).toContainText("501");
  await page.getByTitle("导出 CSV").click();
  await page.getByText("完整查询结果 · 分批导出").click();
  await page.getByText("选择文件", { exact: true }).click();
  await expect
    .poll(() => page.evaluate(() => (window as any).chunks.at(-1)))
    .toBe("done");
  expect(await page.evaluate(() => (window as any).calls)).toEqual([
    "stream",
    "next",
    "next",
  ]);
  const lines = (
    await page.evaluate(() => (window as any).chunks.slice(0, -1).join(""))
  )
    .trim()
    .split("\r\n");
  expect(lines.slice(1)).toEqual(
    Array.from({ length: 1001 }, (_, i) => '"' + i + '","******"'),
  );
});
test("跨库按主键对比只在选中后预览，取消无写入", async ({ page }) => {
  await page.getByTitle("乙库", { exact: true }).click();
  await page.getByTitle("甲库", { exact: true }).click();
  await page.getByText("数据传输", { exact: true }).first().click();
  for (const input of ["源表", "目标表"]) {
    await page.getByLabel(input, { exact: true }).click({ force: true });
    await page.getByLabel(input, { exact: true }).press("Enter");
  }
  await page.getByText("按主键对比数据", { exact: true }).click();
  await page.locator(".changes input").first().check();
  await page.getByText("预览 SQL", { exact: true }).last().click();
  await expect(page.getByText("UPDATE sales", { exact: true })).toBeVisible();
  await page
    .getByRole("button", { name: /^返\s*回$/ })
    .last()
    .click();
  expect(await page.evaluate(() => (window as any).calls)).toEqual(["batch"]);
});

test("超时显示原因，重试成功清除失败提示", async ({ page }) => {
  await page.evaluate(() => {
    const api = (window as any).__TAURI_INTERNALS__;
    const invoke = api.invoke;
    let first = true;
    api.invoke = async (cmd: string, args: any) => {
      if (cmd === "sql_session" && first) {
        first = false;
        throw "请求超时，请检查数据库和网络";
      }
      return invoke(cmd, args);
    };
  });
  const row = page.getByTitle("甲库", { exact: true });
  await row.click();
  const run = page.getByRole("button", { name: /^运行 / }).first();
  await run.click();
  await expect(row).toContainText("请求超时");
  await run.click();
  await expect(page.getByText("继续加载", { exact: true })).toBeVisible();
  await expect(row).not.toContainText("请求超时");
});
test("SQL 收藏夹和可选历史随工作区恢复，重启不重放", async ({ page }) => {
  await page.getByTitle("甲库", { exact: true }).click();
  await page.locator(".play").click();
  await page.getByText("历史记录", { exact: true }).click();
  await page.getByText("随工作区加密保存本项目历史").click();
  await page.getByText("收藏当前查询").click();
  await page.getByPlaceholder("收藏名称").fill("示例语句");
  await page.getByPlaceholder("文件夹，默认常用").fill("值班");
  await page.getByText("保存收藏", { exact: true }).click();
  await expect
    .poll(() => page.evaluate(() => sessionStorage.getItem("fixture")))
    .toContain("示例语句");
  await page.reload();
  await page.getByText("历史记录", { exact: true }).click();
  await expect(page.locator(".favorites")).toContainText("值班");
  await expect(page.locator(".history").first()).toContainText("甲库");
  await expect(
    page.locator(".history").filter({ hasText: "零售示例" }),
  ).toHaveCount(0);
  await page.getByText("示例语句 · 甲库").click();
  expect(await page.evaluate(() => (window as any).calls)).toEqual([]);
});
test("数据库与表结构 SQL 只生成预览", async ({ page }) => {
  const db = page.getByTitle("甲库", { exact: true });
  await db.click();
  await db.click({ button: "right" });
  await page.getByText("新建数据库 SQL").click();
  await page
    .getByPlaceholder("字母、数字或下划线", { exact: false })
    .fill("stage");
  await expect(page.locator(".ant-modal")).toContainText(
    'CREATE DATABASE "stage";',
  );
  await page.locator(".ant-modal-close").click();
  await page.getByTitle("预览 sales").click({ button: "right" });
  await page.getByText("复制表结构 SQL").click();
  await expect(page.locator(".ant-modal:visible")).toContainText(
    'LIKE "public"."sales" INCLUDING ALL',
  );
  await page.getByText("按字段新建表…").click();
  await expect(page.getByPlaceholder("表名", { exact: true })).toHaveValue(
    "sales_copy",
  );
  await expect(page.locator(".design-fields")).toContainText("VARCHAR");
  expect(await page.evaluate(() => (window as any).calls)).toEqual([]);
});
test("自定义分组折叠、拖入与持久化", async ({ page }) => {
  const a = page.getByTitle("甲库", { exact: true }),
    b = page.getByTitle("乙库", { exact: true });
  await a.click({ button: "right" });
  await page.getByText("分组与颜色", { exact: true }).click();
  await page.getByPlaceholder(/输入分组名/).fill("服务组");
  await page.locator(".ant-modal:visible .ant-btn-primary").click();
  const group = page.locator(".custom-folder").filter({ hasText: "服务组" });
  await expect(group).toContainText("1");
  await b.dragTo(group);
  await expect(group).toContainText("2");
  await group.click();
  await expect(a).toBeHidden();
  await page.reload();
  await expect(group).toContainText("2");
});
test("历史按连接、日期、关键字组合过滤，可直接收藏原语句", async ({ page }) => {
  await page.getByTitle("甲库", { exact: true }).click();
  await page.locator(".play").click();
  await expect(page.getByText("继续加载", { exact: true })).toBeVisible();
  await page.getByText("历史记录", { exact: true }).click();
  const entry = page.locator(".history").first();
  await expect(entry).toContainText("甲库");
  await page.getByLabel("历史连接").selectOption({ label: "甲库" });
  await page.getByLabel("执行日期").fill("2001-01-01");
  await expect(entry).toHaveCount(0);
  await page
    .getByLabel("执行日期")
    .fill(await page.evaluate(() => new Date().toLocaleDateString("sv-SE")));
  const term = page.getByPlaceholder("查找 SQL、连接或时间");
  await term.fill("unrelated-keyword");
  await expect(entry).toHaveCount(0);
  await term.fill("甲库");
  await page.getByTitle("收藏这条历史").first().click();
  await page.getByPlaceholder("收藏名称").fill("从历史收藏");
  await page.getByText("保存收藏", { exact: true }).click();
  await expect(page.locator(".favorites")).toContainText("从历史收藏 · 甲库");
});

test("完整 Excel 流式追加直至最后一行，敏感列保持脱敏", async ({ page }) => {
  await page.getByTitle("甲库", { exact: true }).click();
  await page
    .getByRole("button", { name: /^运行 / })
    .first()
    .click();
  await expect(page.getByText("继续加载", { exact: true })).toBeVisible();
  await page.getByTitle("导出 Excel").click();
  await page.getByText("Excel · 全部匹配分表导出").click();
  await page.getByText("选择文件", { exact: true }).click();
  await expect
    .poll(() => page.evaluate(() => (window as any).chunks.at(-1)))
    .toBe("done");
  const rows = await page.evaluate(() => (window as any).chunks);
  expect(rows.length).toBe(1002);
  expect(rows[1000]).toBe("1000:******");
});
