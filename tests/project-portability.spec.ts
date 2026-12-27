import { test, expect, type Page } from "@playwright/test";
async function select(page: Page, name: string) {
  await page.getByTitle(/^项目管理 · /).click();
  await page.getByRole("menuitem", { name, exact: true }).click();
}
test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    const active: { name: string; id: string }[] = [];
    const summary = {
      name: "示例",
      connections: 2,
      ssh: 1,
      docker: 1,
      credentials: 2,
      private: 1,
      drivers: 1,
    };
    let saved = false;
    const calls: string[] = [];
    Object.assign(window, {
      isTauri: true,
      calls,
      __TAURI_INTERNALS__: {
        invoke: async (cmd: string, args: any) => {
          if (cmd === "inventory")
            return {
              profiles: [],
              drivers: [],
              unlocked: [""],
              ops: { projects: active, links: [], assets: [] },
            };
          if (cmd === "project_status")
            return { unlocked: true, configured: true, recovery: true };
          if (cmd === "project_export") {
            if (args.project !== "" || args.passphrase !== "fixture-file")
              throw "目标有误";
            if (args.password !== null && args.password !== "fixture-current")
              throw "验证失败";
            calls.push(args.password ? "with" : "without");
            return summary;
          }
          if (cmd === "project_preview") {
            if (args.passphrase !== "fixture-file") throw "项目包口令错误";
            return { ticket: "ticket", summary };
          }
          if (cmd === "project_import") {
            if (
              args.ticket !== "ticket" ||
              args.name !== "示例 副本" ||
              args.password !== "fixture-new" ||
              args.passphrase !== "fixture-file"
            )
              throw "预览不一致";
            active.push({ name: args.name, id: "imported" });
            calls.push("imported");
            return { id: "imported", recovery: "OH1-fixture" };
          }
          if (cmd === "workspace_backups") {
            if (args.create) {
              saved = true;
              calls.push("manual");
            }
            return {
              items: saved
                ? [
                    {
                      id: "only",
                      kind: "manual",
                      created: 1700123456000000,
                      connections: 2,
                      assets: 1,
                      size: 4096,
                    },
                  ]
                : [],
              notice: "",
            };
          }
          if (cmd === "workspace_restore") {
            if (args.id !== "only") throw "目标有误";
            calls.push("confirm");
            return false;
          }
        },
      },
    });
  });
  await page.goto("/");
});
test("加密项目默认仅配置，选择携带密码时必须补验证", async ({ page }) => {
  for (const withPassword of [false, true]) {
    await select(page, "导出加密项目");
    await page.getByLabel("项目包口令", { exact: true }).fill("fixture-file");
    await page.getByLabel("确认项目包口令").fill("fixture-file");
    const submit = page.getByText("选择保存位置", { exact: true });
    const proof = page.getByLabel("当前项目密码");
    await expect(proof).toHaveCount(0);
    if (withPassword) {
      await page.getByText("包含已保存的数据库和 SSH 登录密码").click();
      await submit.click();
      await expect(page.locator(".ant-modal").getByRole("alert")).toContainText(
        "当前项目密码",
      );
      await proof.fill("fixture-current");
    }
    await submit.click();
    await expect(submit).toBeHidden();
  }
  expect(await page.evaluate(() => (window as any).calls)).toEqual([
    "without",
    "with",
  ]);
});
test("先预览加密项目，再以独立密码创建副本并单独交付恢复密钥", async ({
  page,
}) => {
  await select(page, "导入加密项目");
  const pass = page.getByLabel("项目包口令", { exact: true });
  await pass.fill("wrong");
  const choose = page.getByText("选择项目包并预览");
  await choose.click();
  await expect(page.locator(".ant-modal").getByRole("alert")).toContainText(
    "口令错误",
  );
  await pass.fill("fixture-file");
  await choose.click();
  await expect(page.getByLabel("新项目名称")).toHaveValue("示例 副本");
  await expect(page.locator(".ant-modal")).toContainText("凭据 2");
  expect(await page.evaluate(() => (window as any).calls)).toEqual([]);
  await page.getByLabel("新项目密码").fill("fixture-new");
  await page.getByLabel("确认新密码").fill("fixture-new");
  await page.getByText("创建并导入").click();
  await page.getByText("我已单独保存恢复密钥").click();
  await page.getByRole("button", { name: /^完\s*成$/ }).click();
  await expect(page.getByLabel("当前项目")).toHaveValue("imported");
  expect(
    await page.evaluate(() => JSON.stringify([localStorage, sessionStorage])),
  ).not.toMatch(/fixture-new|fixture-file|OH1-/);
});
test("工作区手动备份，恢复前可取消，二次确认绑定快照", async ({ page }) => {
  await select(page, "工作区备份与恢复");
  await expect(page.getByText(/暂无备份/)).toBeVisible();
  await page.getByText("立即备份", { exact: true }).click();
  await expect(page.locator(".snapshot")).toContainText("手动备份");
  const restore = page.locator(".snapshot button");
  await restore.click();
  await page
    .locator(".ant-modal-confirm")
    .getByRole("button", { name: /取\s*消/ })
    .click();
  expect(await page.evaluate(() => (window as any).calls)).toEqual(["manual"]);
  await restore.click();
  await page.getByText("继续核对").click();
  await expect(restore).toBeEnabled();
  expect(await page.evaluate(() => (window as any).calls)).toEqual([
    "manual",
    "confirm",
  ]);
});
