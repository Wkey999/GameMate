"""Headless Chromium E2E, fixed-clock boundary, and responsive visual verification for Wuwa40Panel.
Uses ONLY tests/wuwa40-panel/fixtureCatalog.json via tests/wuwa40-panel/vite.preview.config.ts.
Zero external network, zero real account/storage persistence, zero production file edits.
"""
from __future__ import annotations

import json
import subprocess
import time
from pathlib import Path
from playwright.sync_api import sync_playwright

PANEL_TEST_DIR = Path(__file__).resolve().parent
TAURI_DIR = PANEL_TEST_DIR.parent.parent
SHOT_DIR = PANEL_TEST_DIR / "screenshots"
OUT_JSON = PANEL_TEST_DIR / "verify_results.json"
PORT = 14931
URL = f"http://127.0.0.1:{PORT}/tests/wuwa40-panel/Wuwa40Preview.html"


def wait_ready(page, url: str, timeout_s: float = 20.0):
    deadline = time.time() + timeout_s
    last_err = None
    while time.time() < deadline:
        try:
            page.goto(url, wait_until="networkidle", timeout=5000)
            page.wait_for_selector("section[aria-label='鸣潮 4.0 新联邦随行面板']", timeout=5000)
            return
        except Exception as exc:
            last_err = exc
            time.sleep(0.3)
    raise RuntimeError(f"Vite preview failed to load: {last_err}")


def main():
    SHOT_DIR.mkdir(parents=True, exist_ok=True)
    proc = subprocess.Popen(
        [
            "cmd", "/c", "pnpm", "exec", "vite",
            "--config", "tests/wuwa40-panel/vite.preview.config.ts",
        ],
        cwd=TAURI_DIR,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        encoding="utf-8",
    )
    try:
        with sync_playwright() as pw:
            browser = pw.chromium.launch()
            results: dict = {"checks": {}, "screenshots": {}, "blocked": [], "errors": []}

            def make_page(vp: dict, fixed_iso: str):
                ctx = browser.new_context(viewport=vp)
                p = ctx.new_page()
                p.clock.install(time=fixed_iso)
                p.on("pageerror", lambda e: results["errors"].append(f"pageerror: {e}"))
                p.on(
                    "console",
                    lambda m: results["errors"].append(f"console.error: {m.text}")
                    if m.type == "error"
                    else None,
                )
                p.route(
                    "**/*",
                    lambda r: r.continue_()
                    if r.request.url.startswith((f"http://127.0.0.1:{PORT}", "data:", "blob:"))
                    else (results["blocked"].append(r.request.url), r.abort()),
                )
                wait_ready(p, URL)
                return ctx, p

            # 1. Fixed clock 2026-12-26 12:00+08:00 (A1 pre-open) — Desktop 1280x720 dark & light
            ctx, p = make_page({"width": 1280, "height": 720}, "2026-12-26T12:00:00+08:00")
            p.wait_for_timeout(150)
            p.screenshot(path=str(SHOT_DIR / "wuwa40-desktop-events-dark.png"), full_page=False)
            ls_len = p.evaluate("() => localStorage.length + sessionStorage.length")

            # Click primary CTA "打开骰子实战"
            p.locator(".gm-w40-hero-cta").get_by_role("button", name="打开骰子实战").click()
            p.wait_for_timeout(60)
            dice_calls = int(p.get_by_test_id("dice-calls").inner_text())

            # Search "旧照片" -> surfaces both photo activities; open 新邦旧痕 -> step 2 -> switch to 昔影寻踪 -> switch back (step preserved!)
            p.get_by_placeholder("搜活动、旧照片、七区、隧铠、角色…").fill("旧照片")
            p.wait_for_timeout(100)
            search_text = p.locator("section[aria-label='鸣潮 4.0 新联邦随行面板']").inner_text()
            both_photos = "新邦旧痕" in search_text and "昔影寻踪" in search_text
            p.locator("article", has_text="新邦旧痕").get_by_role("button", name="查看步骤").click()
            p.wait_for_timeout(80)
            p.get_by_role("button", name="下一步").click()
            p.wait_for_timeout(60)
            step_before_switch = "第 2 / 3 步" in p.locator(".gm-w40-detail").inner_text()
            p.get_by_role("button", name="切到「昔影寻踪」").click()
            p.wait_for_timeout(80)
            switched_to_seek = "昔影寻踪" in p.locator(".gm-w40-detail").inner_text() and "第 1 / 3 步" in p.locator(".gm-w40-detail").inner_text()
            p.get_by_role("button", name="切到「新邦旧痕」").click()
            p.wait_for_timeout(80)
            kept_step_after_return = "第 2 / 3 步" in p.locator(".gm-w40-detail").inner_text()
            p.get_by_role("button", name="返回列表").click()
            p.get_by_placeholder("搜活动、旧照片、七区、隧铠、角色…").fill("")

            # Verify Undo & Reset to unknown on event claim
            wild_card = p.locator("article", has_text="旷野赠礼").first
            wild_card.get_by_role("button", name="领过了").click()
            p.wait_for_timeout(60)
            marked_claimed = "已标记领取" in wild_card.inner_text()
            p.get_by_role("button", name="撤销：标记已领取").click()
            p.wait_for_timeout(60)
            reverted_claimed = "已标记领取" not in wild_card.inner_text()

            results["checks"]["eventsAndPhotoPair"] = {
                "zeroStorageWrites": ls_len == 0,
                "dicePrimaryButtonCallsOnOpenDice": dice_calls == 1,
                "searchOldPhotoShowsBoth": both_photos,
                "photoSwitchIndependentSteps": step_before_switch and switched_to_seek and kept_step_after_return,
                "claimUndoRestores": marked_claimed and reverted_claimed,
            }

            # 2. Switch to light theme + 七区地图 (大盐瑚泉 layer & season correction + undo)
            p.get_by_role("button", name="切浅色").click()
            p.get_by_role("tab", name="七区地图").click()
            p.wait_for_timeout(120)
            region_count = p.locator("article.gm-w40-item").count()
            p.locator("article", has_text="大盐瑚泉").get_by_role("button", name="展开详情").click()
            p.wait_for_timeout(100)
            p.get_by_role("button", name="水下").click()
            p.get_by_role("button", name="丰水").click()
            p.get_by_role("button", name="下一步").click()
            p.wait_for_timeout(100)
            detail_text = p.locator(".gm-w40-detail").inner_text()
            p.screenshot(path=str(SHOT_DIR / "wuwa40-desktop-region-light.png"), full_page=False)
            p.get_by_role("button", name="没看到 / 回第 1 步").click()
            p.wait_for_timeout(80)
            reset_to_step1 = "第 1 / 3 步" in p.locator(".gm-w40-detail").inner_text()
            p.locator(".gm-w40-sticky-bar").get_by_role("button", name="撤销").click()
            p.wait_for_timeout(80)
            undid_to_step2 = "第 2 / 3 步" in p.locator(".gm-w40-detail").inner_text()
            results["checks"]["regions"] = {
                "sevenRegionsShown": region_count == 7,
                "layerSeasonNoticeShown": "已切换为「丰水」" in detail_text and "第 2 / 3 步" in detail_text,
                "resetAndUndoWork": reset_to_step1 and undid_to_step2,
            }

            # 3. 隧铠与角色 tab
            p.get_by_role("tab", name="隧铠与角色").click()
            p.wait_for_timeout(100)
            mech_text = p.locator("section[aria-label='鸣潮 4.0 新联邦随行面板']").inner_text()
            p.get_by_role("button", name="角色与配装").click()
            p.wait_for_timeout(80)
            build_count = p.locator("article.gm-w40-item").count()
            results["checks"]["mechanicsAndBuilds"] = {
                "armorGrowthVisible": "隧铠养成" in mech_text,
                "buildFilterWorks": build_count == 1,
            }
            ctx.close()

            # 4. Fixed clock boundary A1/A2/A3 checks using exact DOM sections
            boundary_cases = {}
            for name, iso in [
                ("a1_before", "2026-12-31T03:59:00+08:00"),
                ("a1_open", "2026-12-31T04:00:00+08:00"),
                ("a2_0959", "2027-01-14T09:59:30+08:00"),
                ("a2_1000", "2027-01-14T10:00:00+08:00"),
                ("a3_feb01_1200", "2027-02-01T12:00:00+08:00"),
            ]:
                bc, bp = make_page({"width": 1280, "height": 720}, iso)
                if bp.get_by_role("button", name="展开已结束").count() > 0:
                    bp.get_by_role("button", name="展开已结束").click()
                    bp.wait_for_timeout(60)
                sections = bp.evaluate("""() => {
                  const res = {};
                  for (const h of document.querySelectorAll('section[aria-label="鸣潮 4.0 新联邦随行面板"] h6')) {
                    const label = h.textContent.trim();
                    const grid = h.closest('.astryx-vstack, div')?.parentElement?.querySelector('.gm-w40-grid');
                    if (label.startsWith('限时进行中') || label.startsWith('即将开放') || label.startsWith('常驻玩法') || label.startsWith('已结束')) {
                      const key = label.split('（')[0];
                      const cards = [...(h.parentElement?.parentElement?.querySelectorAll('article h6') || [])].map(c => c.textContent.trim());
                      res[key] = cards;
                    }
                  }
                  return res;
                }""")
                boundary_cases[name] = {
                    "seekInLimited": "昔影寻踪" in sections.get("限时进行中", []),
                    "seekInUpcoming": "昔影寻踪" in sections.get("即将开放 / 时间待核", []),
                    "bannerP1InLimited": "第一阶段唤取窗口" in sections.get("限时进行中", []),
                    "bannerP1InEnded": "第一阶段唤取窗口" in sections.get("已结束", []),
                    "warzoneInLimited": "战域交锋" in sections.get("限时进行中", []),
                    "dicePermInPermanent": "方块对决·命运博弈（常驻）" in sections.get("常驻玩法", []),
                    "diceBonusInEnded": "方块对决·命运博弈（限时奖励）" in sections.get("已结束", []),
                    "webInviteInLimited": "索拉里斯回归邀约（网页）" in sections.get("限时进行中", []),
                }
                if name == "a3_feb01_1200":
                    bp.screenshot(path=str(SHOT_DIR / "wuwa40-desktop-feb01-split.png"), full_page=False)
                bc.close()
            results["checks"]["clockBoundaries"] = boundary_cases

            # 5. Narrow window 360x800 (list & detail sticky back bar, zero horizontal overflow)
            mc, mp = make_page({"width": 360, "height": 800}, "2026-12-26T12:00:00+08:00")
            mp.get_by_role("button", name="切浅色").click()
            mp.wait_for_timeout(120)
            list_sw = mp.evaluate("() => document.documentElement.scrollWidth")
            mp.screenshot(path=str(SHOT_DIR / "wuwa40-mobile-list-360x800.png"), full_page=False)
            mp.get_by_role("tab", name="七区地图").click()
            mp.locator("article", has_text="大盐瑚泉").get_by_role("button", name="展开详情").click()
            mp.wait_for_timeout(120)
            detail_sw = mp.evaluate("() => document.documentElement.scrollWidth")
            back_visible = mp.locator(".gm-w40-sticky-bar").get_by_role("button", name="返回列表").is_visible()
            mp.screenshot(path=str(SHOT_DIR / "wuwa40-mobile-detail-360x800.png"), full_page=False)
            results["checks"]["mobile360x800"] = {
                "listScrollWidth": list_sw,
                "detailScrollWidth": detail_sw,
                "overflowX": list_sw > 360 or detail_sw > 360,
                "stickyBackVisible": back_visible,
            }
            mc.close()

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
