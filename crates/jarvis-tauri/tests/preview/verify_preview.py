"""Headless Chromium interactive & visual verification for GameContinuityPanel preview.
Uses isolated mock data served from local Vite on 127.0.0.1; zero external network.
Saves screenshots strictly inside tests/preview/screenshots/.
"""
from __future__ import annotations

import json
import subprocess
import time
from pathlib import Path
from playwright.sync_api import sync_playwright

PREVIEW_DIR = Path(__file__).resolve().parent
TAURI_DIR = PREVIEW_DIR.parent.parent
SHOT_DIR = PREVIEW_DIR / "screenshots"
OUT_JSON = PREVIEW_DIR / "verify_results.json"
PORT = 14927
URL = f"http://127.0.0.1:{PORT}/tests/preview/GameContinuityPreview.html"


def wait_for_vite(page, url: str, timeout_s: float = 20.0):
    deadline = time.time() + timeout_s
    last_err = None
    while time.time() < deadline:
        try:
            page.goto(url, wait_until="networkidle", timeout=5000)
            page.wait_for_selector("section[aria-label='游戏续玩与快捷操作']", timeout=5000)
            return
        except Exception as exc:
            last_err = exc
            time.sleep(0.3)
    raise RuntimeError(f"Vite preview did not become ready: {last_err}")


def main():
    SHOT_DIR.mkdir(parents=True, exist_ok=True)
    proc = subprocess.Popen(
        ["cmd", "/c", "pnpm", "exec", "vite", "--host", "127.0.0.1", "--port", str(PORT), "--strictPort"],
        cwd=TAURI_DIR,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        encoding="utf-8",
    )
    try:
        with sync_playwright() as pw:
            browser = pw.chromium.launch()
            ctx = browser.new_context(viewport={"width": 1280, "height": 720})
            p = ctx.new_page()
            errors: list[str] = []
            blocked: list[str] = []
            p.on("pageerror", lambda e: errors.append(f"pageerror: {e}"))
            p.on("console", lambda m: errors.append(f"console.error: {m.text}") if m.type == "error" else None)
            p.route(
                "**/*",
                lambda r: r.continue_()
                if r.request.url.startswith((f"http://127.0.0.1:{PORT}", "data:", "blob:"))
                else (blocked.append(r.request.url), r.abort()),
            )

            wait_for_vite(p, URL)
            p.wait_for_timeout(200)
            results: dict = {"checks": {}, "screenshots": {}, "blocked": blocked, "errors": errors}

            # 1. Desktop dark view screenshot
            p.screenshot(path=str(SHOT_DIR / "continuity-desktop-dark.png"), full_page=False)
            results["checks"]["darkInitial"] = {
                "theme": p.evaluate("() => document.documentElement.dataset.theme"),
                "gameShown": p.locator("section[aria-label='游戏续玩与快捷操作']").inner_text().find("艾尔登法环") >= 0,
                "scrollWidth": p.evaluate("() => document.documentElement.scrollWidth"),
                "innerWidth": p.evaluate("() => window.innerWidth"),
            }

            # 2. Switch to light theme screenshot
            p.get_by_role("button", name="切浅色").click()
            p.wait_for_timeout(150)
            p.screenshot(path=str(SHOT_DIR / "continuity-desktop-light.png"), full_page=False)
            results["checks"]["lightSwitchOk"] = (
                p.evaluate("() => document.documentElement.dataset.theme") == "light"
            )

            # 3. Quick edit + Ctrl+Enter save
            p.get_by_role("button", name="快速编辑").click()
            p.wait_for_timeout(80)
            prog = p.get_by_label("上次进度")
            goal = p.get_by_label("下次目标")
            prog.fill("已击败噩兆，停在史东薇尔城正门。")
            goal.fill("探索城内并挑战接肢葛瑞克。")
            goal.press("Control+Enter")
            p.wait_for_timeout(220)
            panel_text = p.locator("section[aria-label='游戏续玩与快捷操作']").inner_text()
            results["checks"]["editAndCtrlEnterSave"] = {
                "progressUpdated": "已击败噩兆，停在史东薇尔城正门。" in panel_text,
                "goalUpdated": "探索城内并挑战接肢葛瑞克。" in panel_text,
                "actionLog": p.get_by_test_id("action-log").inner_text(),
            }

            # 4. Edit + Escape cancel
            p.get_by_role("button", name="快速编辑").click()
            p.wait_for_timeout(80)
            p.get_by_label("上次进度").fill("不该保存的临时草稿")
            p.get_by_label("上次进度").press("Escape")
            p.wait_for_timeout(100)
            after_esc = p.locator("section[aria-label='游戏续玩与快捷操作']").inner_text()
            results["checks"]["editEscapeCancel"] = {
                "exitedEdit": p.get_by_label("上次进度").count() == 0,
                "keptSaved": "已击败噩兆，停在史东薇尔城正门。" in after_esc,
                "discardedDraft": "不该保存的临时草稿" not in after_esc,
            }

            # 5. Game-switch draft isolation (A -> B -> A)
            p.get_by_role("button", name="快速编辑").click()
            p.wait_for_timeout(80)
            p.get_by_label("上次进度").fill("艾尔登法环未提交草稿-严禁泄漏")
            p.get_by_role("button", name="黑神话：悟空").click()
            p.wait_for_timeout(120)
            wukong_text = p.locator("section[aria-label='游戏续玩与快捷操作']").inner_text()
            wukong_closed_edit = p.get_by_label("上次进度").count() == 0
            p.get_by_role("button", name="快速编辑").click()
            p.wait_for_timeout(80)
            wukong_draft_val = p.get_by_label("上次进度").input_value()
            p.get_by_role("button", name="艾尔登法环").click()
            p.wait_for_timeout(120)
            elden_after_back = p.locator("section[aria-label='游戏续玩与快捷操作']").inner_text()
            results["checks"]["gameSwitchIsolation"] = {
                "wukongClosedEdit": wukong_closed_edit,
                "wukongNoLeak": "艾尔登法环未提交草稿" not in wukong_text and "艾尔登法环未提交草稿" not in wukong_draft_val,
                "wukongHasOwnData": "白雾泽土地庙" in wukong_draft_val,
                "eldenNoAbandonedDraft": "艾尔登法环未提交草稿" not in elden_after_back,
            }

            # 6. Error recovery (draft preserved + retry works) + dark screenshot
            p.get_by_role("button", name="切深色").click()
            p.get_by_role("button", name="模拟保存报错").click()
            p.get_by_role("button", name="快速编辑").click()
            p.wait_for_timeout(80)
            retry_text = "报错后仍保留的进度内容"
            p.get_by_label("上次进度").fill(retry_text)
            p.get_by_role("button", name="保存", exact=True).click()
            p.wait_for_timeout(200)
            err_visible = p.get_by_role("alert").is_visible()
            draft_kept = p.get_by_label("上次进度").input_value() == retry_text
            p.screenshot(path=str(SHOT_DIR / "continuity-desktop-edit-error.png"), full_page=False)
            p.get_by_role("button", name="重试保存").click()
            p.wait_for_timeout(200)
            after_retry = p.locator("section[aria-label='游戏续玩与快捷操作']").inner_text()
            results["checks"]["errorRecovery"] = {
                "errorShown": err_visible,
                "draftPreservedOnError": draft_kept,
                "retrySucceeded": retry_text in after_retry and p.get_by_role("alert").count() == 0,
            }

            # 7. Forget inline confirmation: focus default to 取消, Esc cancels & returns focus, confirm fires
            forget_btn = p.locator("section[aria-label='游戏续玩与快捷操作']").get_by_role("button", name="忘记")
            forget_btn.click()
            p.wait_for_timeout(100)
            confirm_dlg = p.get_by_role("alertdialog")
            dlg_visible = confirm_dlg.is_visible()
            focused_label = p.evaluate("() => document.activeElement?.textContent?.trim() ?? ''")
            p.screenshot(path=str(SHOT_DIR / "continuity-desktop-forget-confirm.png"), full_page=False)
            p.keyboard.press("Escape")
            p.wait_for_timeout(100)
            closed_by_esc = confirm_dlg.count() == 0
            focus_returned = p.evaluate("() => document.activeElement?.textContent?.trim() ?? ''")
            forget_btn.click()
            p.wait_for_timeout(80)
            p.get_by_role("button", name="确认忘记").click()
            p.wait_for_timeout(200)
            after_forget = p.locator("section[aria-label='游戏续玩与快捷操作']").inner_text()
            results["checks"]["forgetConfirm"] = {
                "dialogVisible": dlg_visible,
                "defaultFocusedCancel": focused_label == "取消",
                "closedByEsc": closed_by_esc,
                "focusReturnedToForget": focus_returned == "忘记",
                "clearedAfterConfirm": "暂未记录上次进度" in after_forget and "暂未设定下次目标" in after_forget,
            }

            # 8. Mute / Unmute, Complete, Diagnose callbacks
            p.locator("section[aria-label='游戏续玩与快捷操作']").get_by_role("button", name="静默").click()
            p.wait_for_timeout(180)
            unmute_visible = p.locator("section[aria-label='游戏续玩与快捷操作']").get_by_role("button", name="取消静默").is_visible()
            p.locator("section[aria-label='游戏续玩与快捷操作']").get_by_role("button", name="诊断").click()
            p.wait_for_timeout(80)
            diag_log = p.get_by_test_id("action-log").inner_text()
            p.locator("section[aria-label='游戏续玩与快捷操作']").get_by_role("button", name="完成").click()
            p.wait_for_timeout(180)
            comp_log = p.get_by_test_id("action-log").inner_text()
            results["checks"]["quickActions"] = {
                "mutedToggled": unmute_visible,
                "diagnoseCalled": diag_log.startswith("diagnose"),
                "completeCalled": comp_log.startswith("complete"),
            }

            # 9. Empty state (all 5 panel buttons disabled)
            p.get_by_role("button", name="空态").click()
            p.wait_for_timeout(150)
            p.screenshot(path=str(SHOT_DIR / "continuity-empty-dark.png"), full_page=False)
            panel_btns = p.locator("section[aria-label='游戏续玩与快捷操作'] button")
            btn_count = panel_btns.count()
            all_disabled = all(panel_btns.nth(i).is_disabled() for i in range(btn_count))
            results["checks"]["emptyState"] = {
                "emptyTextShown": "暂未关联当前游戏" in p.locator("section[aria-label='游戏续玩与快捷操作']").inner_text(),
                "buttonCount": btn_count,
                "allDisabled": all_disabled,
            }

            # 10. Compact / small window viewport (360x800 light)
            ctx_m = browser.new_context(viewport={"width": 360, "height": 800})
            pm = ctx_m.new_page()
            pm.on("pageerror", lambda e: errors.append(f"mobile pageerror: {e}"))
            pm.on("console", lambda m: errors.append(f"mobile console.error: {m.text}") if m.type == "error" else None)
            pm.route(
                "**/*",
                lambda r: r.continue_()
                if r.request.url.startswith((f"http://127.0.0.1:{PORT}", "data:", "blob:"))
                else (blocked.append(r.request.url), r.abort()),
            )
            wait_for_vite(pm, URL)
            pm.get_by_role("button", name="切浅色").click()
            pm.wait_for_timeout(150)
            pm.screenshot(path=str(SHOT_DIR / "continuity-compact-360x800-light.png"), full_page=False)
            results["checks"]["compact360x800"] = {
                "scrollWidth": pm.evaluate("() => document.documentElement.scrollWidth"),
                "innerWidth": pm.evaluate("() => window.innerWidth"),
                "overflowX": pm.evaluate("() => document.documentElement.scrollWidth > window.innerWidth"),
            }
            ctx_m.close()

            ctx.close()
            browser.close()

        for f in sorted(SHOT_DIR.glob("*.png")):
            results["screenshots"][f.name] = f.stat().st_size

        OUT_JSON.write_text(json.dumps(results, ensure_ascii=False, indent=2), encoding="utf-8")
        print(json.dumps(results, ensure_ascii=False, indent=2))
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.kill()


if __name__ == "__main__":
    main()
