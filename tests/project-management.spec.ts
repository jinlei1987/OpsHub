import { test, expect, type Page } from "@playwright/test";

async function choose(page: Page, item: string) {
  await page.getByTitle(/^项目管理 · /).click();
  await page.getByRole("menuitem", { name: item, exact: true }).click();
}

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    const destination = "a".repeat(36);
    const active = [{ id: destination, name: "部署项目" }];
    const archived: typeof active = [];
    const unlocked = new Set<string>();
    const profile = {
      id: "db",
      remembered: true,
      profile: {
        name: "演练库",
        kind: "mysql",
        database: "sample",
        username: "fixture",
        host: "db.invalid",
        port: 3306,
        env: "dev",
        tunnel: { id: "s", project: "" },
      },
    };
    const assets = [
      {
        id: "s",
        kind: "ssh",
        project: "",
        name: "应用主机",
        env: "dev",
        host: "example.invalid",
        port: 22,
        user: "demo",
        hasKey: true,
      },
      {
        id: "d",
        kind: "docker",
        project: "",
        name: "测试引擎",
        env: "dev",
        via: "s",
      },
    ];
    const links = [["db", ""]];
    Object.assign(window, {
      isTauri: true,
      __TAURI_INTERNALS__: {
        invoke: async (cmd: string, args: any) => {
          if (cmd === "inventory")
            return structuredClone({
              profiles: [profile],
              unlocked: Array.from(unlocked),
              drivers: ["mysql"],
              ops: { projects: active, links, assets },
            });
          if (cmd === "execute")
            return {
              objects: ["sample_table"],
              version: "fixture",
              paging: true,
            };
          if (cmd === "project_status")
            return { configured: true, unlocked: unlocked.has(args.project) };
          if (cmd === "project_access") {
            unlocked.add(args.project);
            return { count: 0, recovery: null };
          }
          if (cmd === "project_lock_current") {
            if (args.project !== "") throw "目标项目不对";
            if (sessionStorage.getItem("busy")) throw "连接正忙";
            unlocked.delete(args.project);
            return;
          }
          if (cmd === "project_management")
            return structuredClone({
              archived,
              saved: profile.remembered ? ["db", "s"] : ["s"],
            });
          if (cmd === "project_save") {
            active[0].name = args.name;
            return { id: active[0].id, recovery: null };
          }
          if (cmd === "project_archive") {
            const [source, target] = args.restore
              ? [archived, active]
              : [active, archived];
            target.push(source.splice(0, 1)[0]);
            return;
          }
          if (cmd === "project_change_password") {
            if (args.old !== "fixture-old") throw "原项目密码错误";
            return;
          }
          if (cmd === "project_forget") {
            if (args.id !== "db" || args.project !== "") throw "错误的资源";
            profile.remembered = false;
            return;
          }
          if (cmd === "project_link") {
            if (
              args.members.sort().join(",") !== "d,db,s" ||
              args.connection !== "d" ||
              args.project !== destination ||
              args.source !== ""
            )
              throw "关联清单不符";
            for (const id of [args.source, args.project])
              if (!unlocked.has(id)) throw "PROJECT_LOCKED:" + id;
            assets.forEach((a) => (a.project = destination));
            links[0][1] = destination;
            profile.profile.tunnel.project = destination;
          }
        },
      },
    });
  });
  await page.goto("/");
  await expect(page.locator(".tree")).toContainText("演练库");
});
test("演示项目固定，凭据取消记住须确认，旧密码不符保留原状态", async ({
  page,
}) => {
  const manager = page.locator(".manager");
  await choose(page, "项目管理");
  await expect(manager.getByText("删除项目", { exact: true })).toHaveCount(0);
  await expect(manager.getByText("重命名")).toHaveCount(0);
  const db = manager.locator(".item").filter({ hasText: "演练库" });
  await expect(db).toContainText("已保存");
  await page.screenshot({
    path: ".test-results/project-manager.png",
    animations: "disabled",
  });
  await db.getByText("取消记住").click();
  await page.locator(".ant-modal-confirm .ant-btn").first().click();
  await expect(db).toContainText("已保存");
  await db.getByText("取消记住").click();
  await page.getByText("确认取消记住", { exact: true }).click();
  await expect(db).toContainText("未记住");
  await manager.getByText("修改项目密码").click();
  await page.getByLabel("原项目密码").fill("wrong-pass");
  await page.getByLabel("新项目密码", { exact: true }).fill("fixture-new");
  await page.getByLabel("确认新密码").fill("fixture-new");
  await manager.getByText("确认修改").click();
  await expect(manager.getByRole("alert")).toContainText("原项目密码错误");
  await page.getByLabel("原项目密码").fill("fixture-old");
  await manager.getByText("确认修改").click();
  await expect(manager.getByText("修改项目密码")).toBeVisible();
});
test("空项目改名、确认删除、恢复原项目", async ({ page }) => {
  const current = page.getByLabel("当前项目");
  const manager = page.locator(".manager");
  await current.selectOption({ label: "部署项目" });
  await choose(page, "项目管理");
  await manager.getByText("重命名").click();
  await page.getByLabel("项目名称").fill("新项目名");
  await page.locator(".ant-modal .ant-btn-primary").click();
  await expect(current.locator("option:checked")).toHaveText("新项目名");
  await choose(page, "项目管理");
  await manager.getByText("删除项目", { exact: true }).click();
  await page.getByText("确认删除", { exact: true }).click();
  await expect(current).toHaveValue("");
  await expect(current.locator("option")).toHaveCount(1);
  await choose(page, "项目管理");
  await manager.getByText("已删除项目 · 1").click();
  await manager.getByText("恢复项目").click();
  await expect(current.locator("option:checked")).toHaveText("新项目名");
});
test("从 Docker 预览关联资源，逐个解锁并移动，禁止删除非空项目", async ({
  page,
}) => {
  await choose(page, "项目管理");
  const manager = page.locator(".manager");
  await manager
    .locator(".item")
    .filter({ hasText: "测试引擎" })
    .getByText("移至项目")
    .click();
  await expect(page.locator(".move-list .op-line")).toHaveCount(3);
  await page.locator(".ant-modal .ant-select").click();
  await page
    .locator(".ant-select-item-option")
    .filter({ hasText: "部署项目" })
    .click();
  await page.getByText("确认移动", { exact: true }).click();
  for (const name of ["演示项目", "部署项目"]) {
    await expect(page.getByText("解锁项目 · " + name)).toBeVisible();
    await page.getByLabel("项目密码", { exact: true }).fill("fixture-pass");
    await page.getByLabel("项目密码", { exact: true }).press("Enter");
  }
  await expect(page.locator(".op-row")).toHaveCount(3);
  await choose(page, "项目管理");
  await expect(
    manager.getByRole("button", { name: "删除项目", exact: true }),
  ).toBeDisabled();
});

test("关联数据库仍连接时，阻止从 SSH 主机迁移", async ({ page }) => {
  await page.getByTitle("演练库", { exact: true }).click();
  await expect(page.getByTitle("断开连接")).toBeVisible();
  await choose(page, "项目管理");
  await page
    .locator(".manager .item")
    .filter({ hasText: "应用主机" })
    .getByText("移至项目")
    .click();
  await expect(page.locator(".ops-form [role=alert]")).toContainText("演练库");
  await page.locator(".ant-modal .ant-select").click();
  await page
    .locator(".ant-select-item-option")
    .filter({ hasText: "部署项目" })
    .click();
  await expect(page.getByRole("button", { name: "确认移动" })).toBeDisabled();
});

test("锁菜单直达密码与凭据，凭据视图不显示项目操作", async ({ page }) => {
  await expect(
    page.locator(".side-heading").getByTitle("项目管理"),
  ).toHaveCount(0);
  await choose(page, "修改项目密码");
  await expect(page.getByLabel("原项目密码")).toBeVisible();
  await page
    .locator(".manager")
    .getByRole("button", { name: /取\s*消/ })
    .click();
  await expect(page.locator(".manager")).toHaveCount(0);
  await choose(page, "管理已保存凭据");
  const manager = page.locator(".manager");
  await expect(manager.locator(".item")).toHaveCount(2);
  await expect(manager).not.toContainText("移至项目");
  await expect(manager).not.toContainText("测试引擎");
  await manager
    .locator(".item")
    .filter({ hasText: "演练库" })
    .getByText("取消记住")
    .click();
  await page.getByText("确认取消记住", { exact: true }).click();
  await expect(manager.locator(".item")).toHaveCount(1);
  await expect(manager).toContainText("应用主机");
});

test("单项目锁定可取消，失败保留状态，成功后其他项目仍解锁", async ({
  page,
}) => {
  const current = page.getByLabel("当前项目", { exact: true });
  const icon = page.getByTitle(/^项目管理 · /);
  async function unlock() {
    await expect(icon.locator(".lucide-lock-keyhole")).toBeVisible();
    await choose(page, "解锁当前项目");
    const pass = page.getByLabel("项目密码", { exact: true });
    await pass.fill("fixture-pass");
    await pass.press("Enter");
    await expect(icon.locator(".lucide-lock-keyhole-open")).toBeVisible();
  }
  await current.selectOption({ label: "部署项目" });
  await unlock();
  await current.selectOption({ label: "演示项目" });
  await unlock();
  await page.getByTitle("演练库", { exact: true }).click();
  await expect(page.getByTitle("断开连接")).toBeVisible();
  await icon.click();
  await expect(page.getByText("当前项目已解锁")).toBeVisible();
  await page.getByText("锁定当前项目", { exact: true }).hover();
  await page
    .locator(".ant-dropdown:visible")
    .screenshot({ path: ".test-results/project-menu.png" });
  await page.getByText("锁定当前项目", { exact: true }).click();
  await page.locator(".ant-modal-confirm .ant-btn").first().click();
  await expect(icon.locator(".lucide-lock-keyhole-open")).toBeVisible();
  await page.evaluate(() => sessionStorage.setItem("busy", "1"));
  await choose(page, "锁定当前项目");
  await page.getByText("确认锁定", { exact: true }).click();
  await expect(page.getByText("连接正忙")).toBeVisible();
  await expect(page.getByTitle("断开连接")).toHaveCount(1);
  await page.evaluate(() => sessionStorage.removeItem("busy"));
  await choose(page, "锁定当前项目");
  await page.getByText("确认锁定", { exact: true }).click();
  await expect(icon.locator(".lucide-lock-keyhole")).toBeVisible();
  await expect(page.getByTitle("断开连接")).toHaveCount(0);
  await current.selectOption({ label: "部署项目" });
  await expect(icon.locator(".lucide-lock-keyhole-open")).toBeVisible();
  await current.selectOption({ label: "演示项目" });
  await unlock();
});
