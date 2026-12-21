#!/usr/bin/env python3
"""LmDesk i18n 英文界面逐页截图 + DOM 中文残留扫描。
用法: 先起预览 cd frontend && npm run build && npx vite preview --host 127.0.0.1 --port 18767
      ~/workspace/venv-playwright/bin/python frontend/scripts/i18n-screenshot.py
截图存 lmdesk/screenshots/i18n/，残留报告同目录 dom-han-report.json。
mock 连接名/表注释等用户数据类中文会出现在报告里，需人工区分。"""
import asyncio, json, pathlib
from playwright.async_api import async_playwright

ROOT = pathlib.Path(__file__).resolve().parents[2]
OUT = ROOT / "screenshots" / "i18n"
CHROME = "/home/hatch/.cache/ms-playwright/chromium-1260/chrome-linux64/chrome"
report = {}
errors = []

HAN_JS = """() => {
  const han = /[\\u4e00-\\u9fff]/
  const out = new Set()
  const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT)
  let n
  while (n = walker.nextNode()) {
    const t = n.textContent.trim()
    if (t && han.test(t) && n.parentElement?.offsetParent !== null) out.add(t.slice(0, 120))
  }
  document.querySelectorAll('[title],[placeholder],[aria-label]').forEach(el => {
    for (const a of ['title', 'placeholder', 'aria-label']) {
      const v = el.getAttribute(a)
      if (v && han.test(v)) out.add('@' + a + ': ' + v.slice(0, 120))
    }
  })
  return [...out]
}"""

async def main():
    OUT.mkdir(parents=True, exist_ok=True)
    async with async_playwright() as pw:
        b = await pw.chromium.launch(executable_path=CHROME, args=["--no-sandbox"])
        ctx = await b.new_context(viewport={"width": 1440, "height": 900},
                                  permissions=["clipboard-read", "clipboard-write"])
        await ctx.add_init_script(
            "localStorage.setItem('lmdesk-settings', JSON.stringify({'setting:general/基本/语言':'English'}))")
        pg = await ctx.new_page()
        pg.on("pageerror", lambda e: errors.append(str(e)))
        pg.set_default_timeout(6000)
        await pg.goto("http://127.0.0.1:18767/", wait_until="networkidle")
        await pg.wait_for_timeout(1500)

        async def shot(name):
            await pg.wait_for_timeout(350)
            await pg.screenshot(path=str(OUT / f"{name}.png"))
            report[name] = await pg.evaluate(HAN_JS)
            print("shot", name, "han:", len(report[name]))

        async def click_text(text, exact=False):
            loc = pg.get_by_text(text, exact=exact).first
            await loc.scroll_into_view_if_needed()
            await loc.click()
            await pg.wait_for_timeout(800)

        async def open_asset(name):
            await pg.reload(wait_until="networkidle")
            await pg.wait_for_timeout(900)
            await click_text(name, exact=True)
            await pg.wait_for_timeout(600)

        async def step(name, fn):
            try:
                await fn()
            except Exception as e:
                print("FAIL", name, str(e)[:200])
                report[name + " (step-failed)"] = [str(e)[:200]]

        await shot("01-main")
        # 顶栏菜单 + 语言子菜单
        async def top_menu():
            await pg.locator('button[title="Menu"]').click()
            await pg.wait_for_timeout(250)
            await shot("02-top-menu")
            await pg.locator("text=Language").first.hover()
            await pg.wait_for_timeout(250)
            await shot("03-language-submenu")
            await pg.keyboard.press("Escape")
            await pg.mouse.click(700, 450)
        await step("top-menu", top_menu)

        # MySQL 视图及页签
        await step("mysql", lambda: open_asset("Orders MySQL"))
        await shot("04-mysql-tables")
        for i, tab in enumerate(["Query", "ER diagram", "Views", "Sequences"]):
            await step(f"mysql-{tab}", lambda t=tab: click_text(t, exact=True))
            await shot(f"05-mysql-{i}-{tab.replace(' ', '-').lower()}")
        # 表设计器
        async def designer():
            await click_text("Tables", exact=True)
            await pg.get_by_text("orders", exact=True).first.dblclick()
            await pg.wait_for_timeout(700)
            await shot("06-table-data")
            await pg.keyboard.press("Escape")
        await step("designer", designer)

        for name, asset in [("07-postgresql", "User Center PostgreSQL"), ("08-redis", "Cache Redis"),
                            ("09-docker", "Container host Docker"), ("10-ssh-shell", "App server SSH"),
                            ("11-mongodb", "Products MongoDB"), ("12-sqlite", "Local SQLite"),
                            ("13-duckdb", "Local DuckDB"), ("14-sqlserver", "ERP SQLServer"),
                            ("15-sftp", "File Server SFTP"), ("16-serial", "Serial Device"),
                            ("17-telnet", "Switch Telnet"), ("18-local-terminal", "Local terminal")]:
            await step(name, lambda a=asset: open_asset(a))
            await shot(name)
            if name == "09-docker":
                for tab in ["Images", "Networks", "Volumes", "Trend"]:
                    await step(f"docker-{tab}", lambda t=tab: click_text(t, exact=False))
                    await shot(f"09-docker-{tab.lower()}")
            if name == "08-redis":
                await step("redis-key", lambda: click_text("session:9f31ac"))
                await shot("08-redis-key-detail")

        # Agent 窗口
        async def agent():
            await pg.evaluate("location.hash='#/'")
            await pg.wait_for_timeout(250)
            await pg.locator('button[title="Menu"]').click()
            await pg.wait_for_timeout(250)
            await click_text("AI assistant", exact=True)
            await shot("19-agent")
        await step("agent", agent)

        # 设置页各分区
        await pg.evaluate("location.hash='#/setting'")
        try:
            await pg.wait_for_selector(".nav-item", timeout=20000)
        except Exception as e:
            report["setting-load (step-failed)"] = [str(e)[:200]]
        await pg.wait_for_timeout(500)
        await shot("20-setting-appearance")
        for i, item in enumerate(["Terminal", "Basic", "SSH/Terminal", "Database", "CLI",
                                  "Models", "MCP", "Custom Search Engine", "Storage"]):
            async def go(t=item):
                await pg.locator(".nav-item", has_text=t).first.click()
                await pg.wait_for_timeout(350)
            await step(f"setting-{item}", go)
            await shot(f"21-setting-{i}-{item.replace('/', '-').replace(' ', '-').lower()}")
        async def hotkeys():
            await pg.locator(".nav-item").nth(9).click()
            await pg.wait_for_timeout(350)
            await shot("22-setting-hotkeys")
        await step("setting-hotkeys", hotkeys)

        # 全局搜索 / 最近历史
        await pg.evaluate("location.hash='#/'")
        await pg.wait_for_timeout(350)
        async def gsearch():
            await pg.keyboard.press("Control+Shift+F")
            await pg.wait_for_timeout(350)
            await shot("23-global-search")
            await pg.keyboard.press("Escape")
        await step("global-search", gsearch)

        # 导入/导出/回收站/关于/隧道/查询历史（顶栏菜单）
        for label, name in [("Export connections", "24-export"), ("Import Connections", "25-import"),
                            ("Connection recycle bin", "26-trash"), ("SSH tunnel management", "27-tunnels"),
                            ("Query History", "28-query-history")]:
            async def open_dlg(t=label, n=name):
                await pg.locator('button[title="Menu"]').click()
                await pg.wait_for_timeout(250)
                await click_text(t, exact=True)
                await shot(n)
                await pg.keyboard.press("Escape")
                await pg.mouse.click(60, 450)
                await pg.wait_for_timeout(250)
            await step(name, open_dlg)

        # 连接右键菜单 + 编辑器
        async def ctx_menu():
            await pg.get_by_text("Orders MySQL", exact=True).first.click(button="right")
            await pg.wait_for_timeout(350)
            await shot("29-asset-context-menu")
            await pg.mouse.click(700, 450)
        await step("context-menu", ctx_menu)
        async def editor():
            await pg.get_by_text("Orders MySQL", exact=True).first.click(button="right")
            await pg.wait_for_timeout(250)
            await pg.get_by_text("Edit", exact=True).first.click()
            await pg.wait_for_timeout(450)
            await shot("30-asset-editor")
            await pg.keyboard.press("Escape")
        await step("asset-editor", editor)

        # 传输面板
        async def transfer():
            await pg.locator('button[title="File Transfer"]').click()
            await pg.wait_for_timeout(350)
            await shot("31-transfer-panel")
        await step("transfer", transfer)

        (OUT / "dom-han-report.json").write_text(
            json.dumps({"pages": report, "pageErrors": errors}, ensure_ascii=False, indent=1))
        print("pageErrors:", errors[:10])
        await b.close()

asyncio.run(main())
