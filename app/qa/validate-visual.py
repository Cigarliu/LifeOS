"""Measure production D2D surfaces from the isolated 128 x 96 AVC replay.
No desktop screenshots, no OCR fonts or browser installation are required.
These structural tests deliberately make no pixel-equivalence / SSIM claim.
"""
from html import escape
import json
from pathlib import Path
import sys
import subprocess

from PIL import Image, ImageChops

SCENES = """single secondary dual star zoom drag enlarged calendar menu keys
settings startup-moved startup-blocked picker hotkey days warning search filter result text screens jump code gib
about about-update about-download about-ready about-error
update-routes update-custom update-checking update-progress-768 update-badge update-badge-ready
update-retry update-confirm-portable update-confirm update-later update-ready-narrow
conflict typed welcome compatible diag privacy continuity-permission continuity-active gap wide portrait hover highlight highlight-open scroll diag-bottom
ask-setup ask-empty ask-review-draft ask-review-menu ask-rate-limit ask-restored-draft privacy-backup privacy-range ask-greeting ask-permission ask-answer ask-history ask-desktop ask-settings model-editor model-capabilities model-privacy model-direct model-list model-effort ask-image ask-image-permission
ask-table ask-scroll-hover ask-scroll-drag ask-long-scroll
ask-retry-ready ask-reference-question ask-long-trace ask-trace-detail
ask-rich ask-citations ask-code ask-attachments ask-multiline ask-wait ask-stream ask-reveal ask-long-history model-soul model-visual model-quality ask-visual-permission ask-visual-trace
ask-thread ask-context ask-branch ask-scrolled ask-steer model-memory model-editor-768 model-capabilities-768 model-privacy-768 watch-rules watch-review watch-review-auto watch-review-direct watch-hits watch-service watch-d1 watch-official watch-chat-access watch-test-image memory-candidates memory-confirm memory-filter memory-unsaved
history-storage history-tools history-cut history-ocr diag-alerts
guide-search guide-playback guide-ask guide-assistant
mcp-off mcp-clients mcp-consent mcp-scope mcp-scope-768 mcp-error mcp-ready mcp-copy mcp-log mcp-disconnect
frame-export frame-region export-review
ask-region ask-region-draft ask-region-correction ask-memory-sources ask-memory-review""".split()
FOLLOW_FRAMES = (4, 15, 28, 40, 48, 57, 69, 76, 84, 105, 126, 147, 168, 179)
SCENES.extend(f"follow-{i:03}" for i in FOLLOW_FRAMES)

# Region in the reference canvas, minimum pixels of high contrast foreground.
# Labels, keycaps and dividers can shift a few pixels depending on installed fonts.
INK = {
    **{name: (464, 202, 976, 661, 850) for name in SCENES if name.startswith("about")},
    **{name: (410, 150, 1030, 760, 800) for name in SCENES if name.startswith("watch-")},
    **{name: (951, 149, 1370, 635, 300) for name in SCENES if name.startswith("follow-")},
    **{name: (440, 210, 1000, 700, 600) for name in SCENES if name.startswith("guide-")},
    "history-tools": (420,190,1020,693,850),
    "history-ocr": (420,190,1020,693,850),
    "history-cut": (400,180,1040,760,400),
    "memory-filter": (423, 415, 1017, 695, 280),
    "memory-unsaved": (420, 776, 875, 817, 80),
    "memory-candidates": (420, 130, 1017, 766, 1400),
    "ask-memory-sources": (951,145,1370,635,450),
    "ask-memory-review": (972,310,1350,645,500),
    "ask-region-draft": (952, 530, 1370, 747, 380),
    "ask-region-correction": (952, 500, 1370, 747, 380),
    "model-memory": (420, 130, 1017, 766, 1400),
    "ask-context": (950, 160, 1350, 747, 550),
    "ask-thread": (950, 145, 1350, 599, 540),
    "ask-branch": (950, 603, 1350, 747, 340),
    "ask-scrolled": (950, 145, 1350, 599, 620),
    "ask-steer": (950, 624, 1350, 744, 320),
    "model-visual": (732, 354, 1017, 546, 310),
    "model-quality": (732, 448, 1017, 700, 400),
    "ask-visual-permission": (950, 160, 1350, 480, 620),
    "ask-visual-trace": (950, 170, 1350, 584, 1040),
    "model-soul": (420, 130, 1017, 766, 1050),
    "ask-code": (950, 163, 1350, 557, 600),
    "ask-rich": (950, 160, 1350, 589, 670),
    "ask-citations": (950, 160, 1350, 589, 670),
    "ask-stream": (950, 145, 1350, 480, 300),
    "ask-wait": (950, 145, 1350, 480, 130),
    "ask-attachments": (950, 483, 1350, 700, 320),
    "ask-multiline": (950, 500, 1350, 744, 300),
    "ask-long-history": (950, 152, 1350, 678, 720),
    "ask-reveal": (950, 160, 1350, 585, 520),
    "model-editor": (423, 188, 1017, 662, 1500),
    "model-capabilities": (423, 188, 1017, 662, 1500),
    "model-privacy": (423, 188, 1017, 662, 1500),
    "model-direct": (423, 195, 1017, 275, 360),
    "model-list": (423, 523, 893, 640, 260),
    "model-effort": (756, 421, 951, 643, 380),
    "ask-desktop": (952, 146, 1370, 605, 450),
    "ask-setup": (952, 220, 1370, 605, 420),
    "ask-restored-draft": (952,146,1370,626,440),
    "ask-rate-limit": (952,146,1370,626,320),
    "ask-retry-ready": (952,146,1370,626,320),
    "ask-reference-question": (950,552,1376,752,320),
    "ask-long-trace": (950,145,1350,480,260),
    "ask-trace-detail": (950,145,1350,606,1200),
    "ask-greeting": (952, 146, 1370, 595, 140),
    "ask-settings": (545, 174, 626, 210, 30),
    "ask-empty": (952, 220, 1370, 605, 380),
    "ask-permission": (952, 146, 1370, 595, 330),
    "ask-image-permission": (952, 146, 1370, 595, 330),
    "ask-answer": (952, 146, 1370, 595, 430),
    "ask-history": (952, 146, 1370, 595, 240),
    "calendar": (573, 364, 868, 427, 110),
    "menu": (1086, 89, 1343, 475, 700),
    "keys": (512, 184, 709, 710, 1050),
    "picker": (702, 400, 925, 546, 300),
    "days": (755, 464, 832, 640, 65),
    "gib": (850, 391, 929, 641, 110),
    "text": (513, 243, 798, 290, 120),
    "screens": (1090, 80, 1297, 230, 180),
    "diag": (905, 79, 1289, 130, 100),
    "continuity-permission": (485,320,949,590,700),
    "continuity-active": (1010,500,1352,650,250),
    "privacy-range": (485,320,949,590,250),
    "privacy-backup": (485,320,949,590,250),
    "ask-review-menu": (935,478,1257,781,220),
    "ask-review-draft": (949,580,1377,802,300),
    "privacy": (1002, 79, 1350, 129, 90),
    "gap": (367, 354, 1073, 445, 100),
}
for name in "settings hotkey warning conflict".split():
    INK[name] = (477, 170, 721, 697, 800)
for name in "search filter code typed".split():
    INK[name] = (165, 85, 432, 132, 190)
for name in ("welcome", "compatible"):
    INK[name] = (563, 316, 876, 428, 1000)

def foreground(image, box):
    pixels = image.crop(box[:4]).convert("L").histogram()
    return sum(pixels[:150])


def inspect_video(im, lane, landscape=False, portrait=False, enlarged=False):
    # Measure horizontal + vertical spans from the actual decoded, neutral
    # AVC interior. Use the synthetic source aspect ratio, not a golden PNG.
    w, h = im.size
    cx = (.25 if lane == 0 else .75) if landscape else .5
    cy = (.25 if lane == 0 else .71) if portrait else (.5 if enlarged else .45)
    x, y = round(cx*w), round(cy*h)
    p = im.load()
    c = p[x, y]

    def extent(dx, dy):
        for k in range(max(w, h)):
            a, b = x+k*dx, y+k*dy
            if not (0 <= a < w and 0 <= b < h):
                break
            if any(abs(u-v) > 6 for u, v in zip(p[a, b], c)):
                break
        return k

    sw, sh = extent(-1, 0)+extent(1, 0)-1, extent(0, -1)+extent(0, 1)-1
    return {"lane": lane, "rgb": c, "size": [sw, sh], "aspect": round(sw/max(sh, 1), 4)}


def live_diagnostics(root, problems):
    """Require redacted, replayable event records. Latencies are descriptive only."""
    report = json.loads((root / "live-diagnostics.json").read_text(encoding="utf-8"))
    rows = report["events"]
    fields = {"us", "phase", "seq", "tool", "request", "cid", "mid", "revision"}
    if (report["version"] != 1 or not 0 < len(rows) <= report["capacity"] == 256
            or any(set(r) != fields for r in rows)
            or any(a["us"] > b["us"] for a, b in zip(rows, rows[1:]))):
        problems.append("live follow: invalid event trace")
        return
    if any(report["stats"][k] for k in ("late_after_cancel", "view_after_denial",
                                         "presented_while_paused")):
        problems.append("live follow: illegal presentation")
    # Diagnostics are best effort. Assert the complete trace only if the ring
    # reports no losses. The rendered state is always checked independently.
    if not report["dropped"] and not report["overwritten"]:
        if ({r["cid"] for r in rows} != {1}
                or {r["request"] for r in rows} != {1, 2}):
            problems.append("live follow: expected two requests on the same conversation")
        if (report["stats"]["repeated_phases"] or report["stats"]["out_of_order"]
                or report["stats"]["resumed_presentations"] != 1):
            problems.append("live follow: unexpected repeated or reordered UI notification")
        for turn in (1, 2):
            phases = [r["phase"] for r in rows if r["request"] == turn]
            steps = ["Started", "Preview"]
            if turn == 2:
                steps.extend(["Paused", "Resumed"])
            steps.extend(["Delivered", "Completed"])
            if ("Usage" not in phases or not set(steps).issubset(phases)
                    or any(phases.index(a) >= phases.index(b) for a, b in zip(steps, steps[1:]))):
                problems.append(f"live follow: incomplete event path for turn {turn}")
                continue
            # Match the UI to the preview's own stamp, not a presentation of
            # the earlier text lookup or the final answer.
            preview = next(r for r in rows if r["request"] == turn and r["phase"] == "Preview")
            path = [r["phase"] for r in rows if r["request"] == turn and r["seq"] == preview["seq"]]
            if [p for p in path if p in ("Preview", "UiReceived", "Presented")][:3] != [
                    "Preview", "UiReceived", "Presented"]:
                problems.append(f"live follow: missing native preview for turn {turn}")


def live_follow(root, changes, problems):
    """The server withholds each tool follow-up until its action is visible."""
    live_diagnostics(root, problems)
    timing = json.loads((root / "live-timing.json").read_text(encoding="utf-8"))
    frames = timing["frames"]
    if timing["fps"] != 12 or len(frames) != 96:
        problems.append("live follow: missing samples")
        return
    for i, frame in enumerate(frames):
        waiting = (i - 6) // 12 + 1 if 6 <= i < 42 else 5 if 54 <= i < 88 else 0
        state = "working" if i < 42 or 48 <= i < 88 else "done"
        turn = 1 if i < 48 else 2
        if (frame["frame"] != i or frame["state"] != state or frame["waiting"] != waiting
                or frame["turn"] != turn or frame["issued"] != frames[0]["issued"] + (turn-1)*4000
                or frame["replay"] or (waiting and not frame["enabled"])
                or frame["paused"] != (66 <= i < 74)
                or frame["pending"] != (waiting in (2, 5))):
            problems.append(f"live follow: invalid worker/renderer synchronization at {i}")
        with Image.open(root / f"live-{i:03}.png") as image:
            if image.size != (1440, 900) or image.format != "PNG":
                problems.append(f"live follow: invalid frame {i}")
            image.verify()
    main, zoom, secondary = [frames[i] for i in (17, 29, 41)]
    if (not zoom["pending"] or secondary["pending"] or
            any(not f["estimated"] or not f["tokensPerSecond"] or f["tokensPerSecond"] <= 0
                for f in (main,zoom,secondary)) or
            not (0 < main["outputTokens"] <= zoom["outputTokens"] <= secondary["outputTokens"])):
        problems.append("live follow: incorrect in-flight image or generation counters")
    if (frames[5]["at"] == main["at"] or main["lane"] != 0 or main["at"] != zoom["at"]
            or zoom["lane"] != 0 or zoom["bounds"] != [1700, 6200, 3840, 8020]
            or secondary["lane"] != 1 or secondary["at"] != main["at"] + 120000
            or len({f["rail"] for f in frames[6:18]}) < 3):
        problems.append("live follow: missing animated seek, region or screen switch")
    # A stale first-turn wake and completion were injected at frame 48.
    if any(f["at"] != secondary["at"] or f["lane"] != 1 or f["bounds"] is not None
           or f["outputTokens"] or f["tokensPerSecond"] is not None or f["receipts"]
           for f in frames[48:54]):
        problems.append("live follow: stale preview, receipt or meter crossed the turn boundary")
    if (frames[0]["issued"] != secondary["at"] + 2000 or frames[47]["receipts"] != 3
            or frames[95]["receipts"] != 1 or frames[95]["at"] != secondary["at"]
            or any(f["receipts"] or not f["estimated"] or not f["tokensPerSecond"]
                   or f["tokensPerSecond"] <= 0 or f["outputTokens"] <= 0
                   for f in frames[54:88])):
        problems.append("live follow: invalid selected time, receipt or meter on follow-up")
    if (any(f["lane"] != 1 or f["at"] != secondary["at"]
            or f["bounds"] != [5900, 4050, 8600, 5050] for f in (frames[65], frames[87]))
            or any(f["at"] != secondary["at"] + 1000 or f["bounds"] is not None
                   for f in frames[66:74])):
        problems.append("live follow: direct current-frame crop, pause or resume failed")
    region = (58, 183, 893, 658)
    for a, b, rect, minimum in (
        (5, 17, (8, 824, 1432, 900), 750),
        (17, 29, region, 72000),
        (29, 41, region, 90000),
        (53, 65, region, 35000),
        (65, 73, region, 35000),
        (73, 87, region, 35000),
    ):
        with Image.open(root / f"live-{a:03}.png") as first, Image.open(root / f"live-{b:03}.png") as second:
            delta = ImageChops.difference(first.crop(rect).convert("RGB"), second.crop(rect).convert("RGB"))
            changed = sum(delta.convert("L").histogram()[16:])
            changes[f"live-{b:03}"] = changed
            if changed < minimum:
                problems.append(f"live follow: no visible change between {a} and {b}")
    try:
        from imageio_ffmpeg import get_ffmpeg_exe
        ffmpeg = get_ffmpeg_exe()
    except ImportError:
        ffmpeg = "ffmpeg"
    subprocess.run([
        ffmpeg, "-v", "error", "-y", "-framerate", "12", "-i", root / "live-%03d.png",
        "-frames:v", str(len(frames)), "-c:v", "libx264", "-threads", "2", "-crf", "18",
        "-pix_fmt", "yuv420p", "-movflags", "+faststart", root / "live-follow.mp4",
    ], check=True, timeout=60)


def main(root):
    evidence = {}
    problems = []
    cards = []
    for name in SCENES:
        local = []
        path = root / (name + ".png")
        entry = evidence[name] = {"problems": local}
        wanted = {"wide": (1920, 1080), "portrait": (1080, 1920)}.get(name, (1440, 900))
        if name.endswith("-768"):
            wanted = (1366, 768)
        if name == "update-ready-narrow":
            wanted = (1024, 768)
        try:
            with Image.open(path) as source:
                if source.size != wanted or source.format != "PNG":
                    raise ValueError(f"expected {wanted} PNG, got {source.size} {source.format}")
                if "A" in source.getbands() and source.getextrema()[3][0] != 255:
                    local.append("unexpected transparent pixels")
                image = source.convert("RGB")
            entry["canvas"] = wanted
            lo, hi = image.convert("L").getextrema()
            if name != "enlarged" and hi-lo < 80:
                local.append("flat or blank image")
            if name in ("watch-service","watch-d1","watch-official","watch-test-image","watch-chat-access"):
                for area, minimum in [((445,101,665,145),220), ((408,174,692,212),120),
                                      ((702,174,1032,212),100), ((408,300,493,326),50),
                                      ((408,509,970,539),120), ((408,539,970,563),200),
                                      ((408,565,970,595),110), ((408,595,970,619),200),
                                      ((408,621,970,651),160), ((408,651,970,675),200),
                                      ((744,106,850,142),65), ((861,106,967,142),65),
                                      ((424,681,1016,717),200)]:
                    if foreground(image,area)<minimum:
                        local.append(f"missing decision service control or disclosure at {area}")
                left = min(image.getpixel((430,189)))>246
                right = min(image.getpixel((585,189)))>246
                if (left,right)!=(name!="watch-official",name=="watch-official"):
                    local.append("wrong selected provider")
                for y in (527,583,639):
                    r,g,b=image.getpixel((994,y))
                    if name!="watch-chat-access" and (b-r>150)!=(name in ("watch-service","watch-test-image")):
                        local.append("incorrect background grant after switching services")
            if name in ("follow-028","follow-048","ask-region","ask-region-draft"):
                blue = sum(1 for r,g,b in image.crop((46,150,907,700)).getdata()
                           if b>208 and b-r>135 and b-g>92 and g<150)
                entry["selectionPixels"] = blue
                if blue < 520:
                    local.append("missing focus or user selection outline")
            review_modes = ("watch-review", "watch-review-auto", "watch-review-direct")
            if name in review_modes:
                for i, x in enumerate((423, 529, 635)):
                    r, g, b = image.getpixel((x, 660))
                    if (b-r > 150) != (name == review_modes[i]):
                        local.append("wrong per-rule image mode")
                for area in ((408,474,1032,501),(408,503,1032,529),(408,532,1032,558),(408,561,1032,587),
                             (408,605,628,634),(633,605,1032,634)):
                    if foreground(image, area) < 100:
                        local.append(f"missing watch consent text at {area}")
                if foreground(image,(408,685,1032,713)) < 100:
                    local.append("missing per-rule image disclosure")
            if name.startswith("ask-scroll") or name in ("ask-table","ask-long-scroll"):
                if foreground(image,(954,149,1370,640))<1800:
                    local.append("empty chat viewport")
                if foreground(image,(1085,97,1189,128))<60:
                    local.append("missing follow switch")
                if foreground(image,(1193,97,1223,128))<35:
                    local.append("missing header jump action")
                if name=="ask-scroll-hover":
                    with Image.open(root/"ask-table.png") as base:
                        diff=ImageChops.difference(image,base.convert("RGB"))
                        if not diff.crop((1379,141,1392,650)).getbbox():
                            local.append("scrollbar does not expand")
                        if diff.crop((955,146,1371,637)).getbbox():
                            local.append("text reflowed on hover")
            if name == "hover":
                with Image.open(root / "single.png") as base:
                    diff = ImageChops.difference(image, base.convert("RGB"))
                    if diff.crop((1314, 24, 1317, 27)).getbbox():
                        local.append("hover escapes circular control")
                    if not diff.crop((1323, 30, 1340, 40)).getbbox():
                        local.append("missing hover feedback")
            if name == "highlight" and min(image.getpixel((871, 44))) < 250:
                local.append("query hover changed the white field")
            if name in ("highlight", "highlight-open", "scroll"):
                box = {"highlight": (321, 252, 371, 278), "highlight-open": (635, 220, 787, 300),
                       "scroll": (321, 409, 371, 444)}[name]
                count = sum(1 for r,g,b in image.crop(box).getdata() if r>180 and r>b+45 and g>b+20)
                entry["keywordPixels"]=count
                # In this image the first glyph begins near x646, the last
                # finishes near x756, and the comma starts near x762.
                if name=="highlight-open":
                    xs=[x for x in range(620,795) for y in range(240,286)
                        if (lambda r,g,b:r>180 and r>b+45 and g>b+20)(*image.getpixel((x,y)))]
                    if not xs or not (638<=min(xs)<=646 and 756<=max(xs)<=762):
                        local.append("keyword border cuts a glyph or includes adjacent punctuation")
                    else:
                        entry["horizontalBounds"]=[min(xs),max(xs)]
                if count < (130 if name=="highlight-open" else 16):
                    local.append(f"missing OCR highlight in {box}")
            if name.startswith("about") or name in ("update-retry","update-later","update-checking","update-custom"):
                top = 154 if name == "update-custom" else (182 if name in ("about", "about-error", "update-checking") else 99)
                for x, right, label in ((431, 695, "build"), (699, 812, "project"), (813, 1009, "commit")):
                    if foreground(image, (x, top+60, right, top+94)) < 45:
                        local.append(f"missing {label} information")
                if top == 99 and foreground(image, (449, 331, 991, 457)) < 520:
                    local.append("missing release notes")
                if top == 99:
                    if foreground(image, (449, 456, 965, 464)) > 12:
                        local.append("release notes clipped on a partial line")
                    if name == "update-later" and foreground(image, (449,436,965,455)) < 90:
                        local.append("missing final line after scrolling")
                if name == "about-download":
                    # The 42% fixture fills 228 of the 542 logical pixels.
                    def filled(x):
                        r, g, b = image.getpixel((x, 293))
                        return b-r > 100 and b-g > 70
                    length = sum(filled(x) for x in range(449, 991))
                    entry["progressPixels"] = length
                    if not 224 <= length <= 232:
                        local.append(f"unexpected download progress: {length} pixels")
                if name == "about":
                    for row, on in enumerate([True, True, False]):
                        x, y = 967, top+273+41*row
                        blue = sum(1 for r,g,b in image.crop((x,y,x+42,y+24)).getdata() if b-r > 120)
                        if (blue > 350) != on:
                            local.append(f"wrong default in update preference {row}")
                if name == "update-custom" and foreground(image, (431,610,1009,651)) < 140:
                    local.append("missing mirror URL")
            if name == "update-routes":
                for index in range(6):
                    if foreground(image, (751,361+36*index,990,397+36*index)) < 35:
                        local.append(f"missing route option {index}")
            if name.startswith("update-confirm"):
                if foreground(image,(500,431,940,480)) < 340:
                    local.append("missing recording interruption notice")
                if foreground(image,(814,515,956,553)) < 3000 or foreground(image,(706,515,802,553)) < 30:
                    local.append("missing confirm or later action")
            if name in ("update-badge","update-badge-ready"):
                if foreground(image,(184,26,331,58)) < 60:
                    local.append("missing interactive update badge")
                if name == "update-badge":
                    blue = sum(1 for r,g,b in image.crop((209,51,291,54)).getdata() if b-r > 100 and b-g > 70)
                    entry["badgeProgressPixels"] = blue
                    if not 55 <= blue <= 145:
                        local.append(f"missing or inaccurate title bar progress ({blue})")
            if name in ("update-progress-768","update-ready-narrow"):
                scale = min(wanted[0]/658,wanted[1]/782,1.)
                offset = [round((size-s*scale)/2) for size,s in zip(wanted,(1440,900))]
                for box, minimum in (((448,220,991,297),210),((449,331,991,457),320),
                                     ((890,737,1009,775),20),((431,531,1009,630),140)):
                    bounds = tuple(round(offset[i%2]+n*scale) for i,n in enumerate(box))
                    if foreground(image,bounds) < minimum:
                        local.append(f"compact update content missing at {bounds}")
            model_pages = ("model-editor", "model-capabilities", "model-privacy")
            if name.startswith("model-") and name.endswith("-768"):
                # Design canvas is letterboxed at scale 768/900, x offset 69.
                if foreground(image, (429, 106, 939, 144)) < 100 or foreground(image, (430, 157, 935, 551)) < 900:
                    local.append("missing compact model tabs or fields")
                if foreground(image, (735, 660, 830, 700)) < 25 or foreground(image, (837, 660, 939, 700)) < 2000:
                    local.append("missing compact model actions")
            if name in ("model-memory","memory-candidates"):
                for y in (128,188,248):
                    if foreground(image, (423, y, 957, y+57)) < 180:
                        local.append(f"missing memory setting at {y}")
                if name == "memory-candidates":
                    for x in (866,941):
                        if foreground(image, (x,420,x+76,456)) < 30:
                            local.append("missing choice on pending preference")
                if foreground(image, (552, 321, 877, 351)) < 80:
                    local.append("missing immediate-effect notice beside preferences")
                if foreground(image, (910, 362, 1017, 403)) < 3000 or not 30 < foreground(image, (900, 776, 1017, 817)) < 1000:
                    local.append("expected one primary preference action and a secondary Back")
            if name in model_pages:
                # The selected segment has an opaque white fill on a blue-gray track.
                for i in range(3):
                    left = 427 + 196*i
                    if (min(image.getpixel((left+20, 146))) >= 249) != (i == model_pages.index(name)):
                        local.append(f"incorrect model tab selection {i}")
                    if foreground(image, (left, 127, left+194, 165)) < 40:
                        local.append(f"missing model tab {i}")
                if (foreground(image, (784, 776, 889, 817)) < 45 or
                        foreground(image, (900, 776, 1017, 817)) < 3000):
                    local.append("model footer actions missing or shifted")
            if name == "settings":
                if foreground(image, (709, 698, 827, 728)) < 35:
                    local.append("missing AI assistant connection entry")
                if foreground(image, (836, 698, 949, 728)) < 35:
                    local.append("missing About entry")
                gray = image.convert("L")
                for x, y, w, h, low in ((489, 177, 44, 29, 15), (490, 251, 150, 22, 10)):
                    rows = sum(gray.crop((x, i, x+w, i+1)).getextrema()[0] < 130
                               for i in range(y, y+h))
                    if rows < low:
                        local.append(f"cropped DirectWrite label at {x},{y}: {rows} rows")
            if name.startswith("mcp-"):
                # Measure the actual controls at the native resolution. A config
                # entry does not imply that a successful query took place.
                scale = max(min(wanted[0]/1440, wanted[1]/900), min(min(wanted)/688, 1.))
                offset = ((wanted[0]-1440*scale)/2, (wanted[1]-900*scale)/2)
                def ink_at(box, minimum):
                    bounds = tuple(round(offset[i%2]+v*scale) for i,v in enumerate(box))
                    if foreground(image,bounds) < minimum*scale*scale:
                        local.append(f"missing assistant control or privacy text at {bounds}")
                def check_power(x,y,on):
                    r,g,b = image.getpixel((round(offset[0]+x*scale), round(offset[1]+y*scale)))
                    if (b-r>140) != on:
                        local.append(f"incorrect permission toggle at {x},{y}")
                if name=="mcp-disconnect":
                    ink_at((480,389,948,474),220)
                    ink_at((827,510,948,548),2600)
                    ink_at((706,510,816,548),25)
                else:
                    ink_at((424,143,951,183),230)
                    ink_at((426,703,536,750),28)
                if name in ("mcp-off","mcp-clients","mcp-ready"):
                    check_power(945,166,name!="mcp-off")
                    for i in range(5):
                        ink_at((442,242+i*68,606,284+i*68),30)
                    ink_at((424,584,1016,644),360)
                if name in ("mcp-consent","mcp-scope","mcp-scope-768","mcp-copy","mcp-error"):
                    ink_at((425,260,1016,364),230)
                    ink_at((644,375,1012,416),35)
                    ink_at((426,574,1014,639),350)
                    ink_at((851,707,1012,744),3400)
                    check_power(962,466,name in ("mcp-scope","mcp-scope-768","mcp-error"))
                    check_power(962,526,False)
                if name=="mcp-error":
                    ink_at((428,645,1013,677),180)
                if name=="mcp-log":
                    for i in range(7):
                        ink_at((447,240+56*i,987,286+56*i),140)
            if name in INK:
                box = INK[name]
                n = entry["foreground"] = foreground(image, box)
                if n < box[-1]:
                    local.append(f"low foreground contrast at {box[:4]} ({n})")
            if name in ("single", "secondary", "dual", "zoom", "star", "drag", "result", "jump"):
                if foreground(image, (42, 20, 161, 62)) < 150:
                    local.append("missing header")
                if foreground(image, (615, 768, 830, 813)) < 90:
                    local.append("missing time control")
            if name in ("dual", "wide", "portrait", "single", "secondary", "enlarged"):
                dual = name in ("dual", "wide", "portrait")
                lanes = [0, 1] if dual else [int(name == "secondary")]
                frames = entry["frames"] = []
                for lane in lanes:
                    frame = inspect_video(image, lane, dual and name != "portrait",
                                          name == "portrait", name == "enlarged")
                    frames.append(frame)
                    rgb = frame["rgb"]
                    if max(rgb)-min(rgb)>9 or not (8 < rgb[0] < 228):
                        local.append(f"missing neutral AVC frame {lane}")
                    if abs(frame["aspect"] - 4/3) > .065 or min(frame["size"]) < 385:
                        local.append(f"clipped, stretched or missing frame {lane}")
                if dual and abs(frames[0]["rgb"][0]-frames[1]["rgb"][0]) < 30:
                    local.append("both outputs show the same luminance")
            if name == "star":
                colors = image.crop((1166, 773, 1206, 813)).getcolors(1600) or []
                if sum(n for n, (r, g, b) in colors if r > 185 and 95 < g < 220 and b < 110) < 12:
                    local.append("bookmark not visibly active")
        except (OSError, ValueError) as exc:
            local.append(str(exc))
        print(name, json.dumps(entry, ensure_ascii=True))
        problems.extend(f"{name}: {msg}" for msg in local)
        cards.append(f'<a href="{name}.png"><img loading="lazy" src="{name}.png" alt="{name}">{name}</a>')
    changes = {}
    try:
        timing = json.loads((root / "follow-timing.json").read_text(encoding="utf-8"))
        frames = timing["frames"]
        if timing["fps"] != 12 or len(frames) != 180 or any(
                q["frame"] != i or abs(q["milliseconds"] - i * 1000 / 12) > 1 for i, q in enumerate(frames)):
            problems.append("follow: invalid sample sequence")
        if (not frames[4]["enabled"] or not frames[15]["enabled"] or frames[15]["at"] == frames[4]["at"]
                or frames[28]["at"] != frames[15]["at"] or frames[28]["bounds"] == frames[15]["bounds"]
                or frames[40]["lane"] != 1 or not frames[48]["merged"] or not frames[57]["paused"]
                or frames[69]["paused"] or any((f["step"], f["total"]) != (5, 5) for f in frames[69:79])
                or any(not frames[i]["replay"] or frames[i]["step"] != k or frames[i]["total"] != 5
                       or frames[i]["lane"] != int(k >= 3) for k, i in enumerate((84, 105, 126, 147, 168), 1))
                or frames[179]["replay"] or frames[179]["at"] != frames[4]["at"]):
            problems.append("follow: default tracking, zoom, lane switch, coalescing, pause, replay or return failed")
        if timing["complete"]:
            live_follow(root, changes, problems)
            for i in range(180):
                with Image.open(root / f"follow-{i:03}.png") as frame:
                    if frame.size != (1440,900) or frame.format != "PNG":
                        problems.append(f"follow: wrong format for frame {i}")
                    frame.verify()
    except (OSError, KeyError, IndexError, ValueError, SyntaxError) as exc:
        problems.append(f"follow: {exc}")
    for a, b, rect, minimum in (
        ("guide-ask","guide-assistant",(575,558,978,599),200),
        ("mcp-off","mcp-clients",(822,136,982,187),300),
        ("mcp-clients","mcp-consent",(423,227,1016,640),4800),
        ("mcp-consent","mcp-scope",(424,257,1017,550),1000),
        ("mcp-scope","mcp-error",(425,645,1015,680),250),
        ("mcp-consent","mcp-copy",(427,141,1014,226),450),
        ("mcp-clients","mcp-ready",(609,230,993,365),500),
        ("mcp-ready","mcp-log",(430,226,1013,610),5000),
        ("mcp-consent","mcp-disconnect",(469,341,966,558),3000),
        ("settings","startup-moved",(650,238,904,287),520),
        ("settings","startup-blocked",(650,238,904,287),520),
        ("startup-moved","startup-blocked",(650,238,904,287),210),
        ("about", "about-error", (449, 305, 991, 370), 440),
        ("about-error", "about", (965, 494, 1010, 566), 200),
        ("about-update", "about-download", (449, 221, 991, 300), 2400),
        ("about-download", "about-ready", (851, 222, 991, 258), 2400),
        ("update-badge", "update-badge-ready", (174, 26, 330, 58), 380),
        ("update-confirm-portable", "update-confirm", (484,384,956,412), 260),
        ("about-ready", "update-later", (449,259,991,285), 280),
        ("update-retry", "about-download", (449,221,991,300), 2400),
        ("follow-004","follow-015",(8,824,1432,900),750),
        ("follow-015","follow-028",(58,183,893,658),72000),
        ("follow-028","follow-040",(58,183,893,658),90000),
        ("follow-040","follow-048",(58,183,893,658),35000),
        ("follow-048","follow-057",(41,84,910,137),500),
        ("follow-069","follow-076",(950,150,1370,640),1000),
        ("follow-076","follow-084",(58,183,893,658),90000),
        ("follow-084","follow-105",(58,183,893,658),72000),
        ("follow-105","follow-126",(58,183,893,658),90000),
        ("follow-147","follow-168",(58,183,893,658),35000),
        ("follow-168","follow-179",(58,183,893,658),90000),
        ("watch-chat-access","watch-service",(408,466,1032,680),1100),
        ("watch-service","watch-test-image",(408,688,1032,728),300),
        ("ask-memory-sources","ask-memory-review",(970,270,1350,650),1500),
        ("guide-search","guide-playback",(440,220,1000,682),600),
        ("guide-playback","guide-ask",(440,220,1000,682),600),
        ("history-tools","history-cut",(420,210,1020,700),800),
        ("history-tools","history-ocr",(410,180,1030,752),250),
        ("frame-export","frame-region",(0,0,1440,900),600),
        ("model-memory","memory-candidates",(422,126,1018,749),300),
        ("watch-rules", "watch-hits", (410, 180, 1030, 760), 1800),
        ("watch-rules", "watch-review", (410, 180, 1030, 760), 1800),
        ("watch-review", "watch-review-auto", (408, 641, 732, 679), 4000),
        ("watch-review-auto", "watch-review-direct", (408, 641, 732, 679), 4000),
        ("watch-d1","watch-official",(408,174,692,212),500),
        ("watch-service","watch-d1",(408,243,1032,465),650),
        ("watch-service", "watch-review", (410, 180, 1030, 760), 1800),
        ("welcome", "compatible", (510, 436, 930, 595), 2000),
        ("diag", "diag-alerts", (908, 160, 1355, 560), 1000),
        ("diag", "diag-bottom", (908, 222, 1355, 702), 3000),
        ("model-editor", "model-capabilities", (423, 188, 1017, 662), 7000),
        ("model-capabilities", "model-privacy", (423, 188, 1017, 662), 7000),
        ("model-privacy", "model-visual", (732, 354, 1017, 546), 1100),
        ("model-privacy", "model-quality", (732, 448, 1017, 700), 1100),
        ("model-privacy", "model-memory", (423, 132, 1017, 640), 5000),
        ("ask-thread", "ask-context", (950, 260, 1350, 747), 1600),
        ("ask-thread", "ask-branch", (950, 600, 1350, 746), 970),
        ("ask-thread", "ask-scrolled", (950, 170, 1350, 560), 1800),
        ("ask-scrolled", "ask-steer", (950, 614, 1350, 747), 860),
        ("ask-rich","ask-visual-trace",(950,200,1350,550),1450),
        ("model-editor", "model-list", (423, 523, 893, 640), 1100),
        ("model-privacy", "model-direct", (975, 212, 1017, 237), 300),
        ("model-capabilities", "model-effort", (756, 421, 951, 643), 1100),
        ("ask-wait", "ask-stream", (950, 185, 1350, 495), 630),
        ("ask-long-trace", "ask-trace-detail", (950,185,1350,605), 1100),
        ("ask-rate-limit", "ask-retry-ready", (1140,166,1370,540), 170),
        ("ask-answer", "ask-reference-question", (950,539,1376,752), 550),
        ("ask-rich", "ask-code", (950, 150, 1350, 594), 1900),
        ("model-privacy", "model-soul", (423, 132, 1017, 640), 5000),
        ("ask-image", "ask-multiline", (950, 460, 1350, 743), 680),
        ("ask-empty", "ask-answer", (952, 145, 1370, 599), 2000),
        ("ask-setup", "ask-empty", (952, 145, 1370, 599), 1800),
        ("ask-greeting", "ask-answer", (952, 145, 1370, 599), 1200),
        ("ask-answer", "ask-permission", (952, 145, 1370, 599), 1500),
        ("ask-image-permission", "ask-permission", (952, 145, 1370, 599), 1500),
        ("settings", "picker", (662, 389, 950, 569), 1000),
        ("settings", "hotkey", (770, 436, 922, 496), 110),
        ("settings", "days", (745, 456, 853, 650), 500),
        ("settings", "gib", (838, 384, 947, 649), 500),
        ("settings", "warning", (491, 669, 950, 727), 1000),
    ):
        if evidence[a]["problems"] or evidence[b]["problems"]:
            continue
        with Image.open(root/(a+".png")) as first, Image.open(root/(b+".png")) as second:
            delta = ImageChops.difference(first.crop(rect).convert("RGB"), second.crop(rect).convert("RGB"))
            changed = sum(delta.convert("L").histogram()[16:])
            changes[b] = changed
            if changed < minimum:
                problems.append(f"{b}: no meaningful control change from {a}, {changed} pixels")
    data = {"screens": evidence, "changed_pixels": changes, "failures": problems}
    (root/"visual-checks.json").write_text(json.dumps(data, indent=2), encoding="utf-8")
    html = """<!doctype html><meta charset=utf-8><title>LifeOS 1.3.0 · Native QA</title>
    <style>body{font:15px 'Segoe UI',sans-serif;margin:4%;color:#182744;background:#f5f8ff}
    main{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(340px,100%),1fr));gap:24px}
    a{color:inherit;text-decoration:none}img{display:block;width:100%;border-radius:12px;margin-bottom:8px}
    pre{color:#923d25;white-space:pre-wrap}</style>
    <h1>LifeOS 1.3.0 · 原生回溯</h1>
    <p>使用两路 128 × 96 合成 AVC 录像，检查画面比例、双屏区分、文字对比度及控件状态变化。点击图片查看原图。</p>
    <p>跟随序列使用两路 1920 × 1080 合成素材，按每秒 12 帧采样原生画面，覆盖同帧放大、换屏、手动接管、回放和返回。此项只验证交互与绘制，真实历史性能需单独验收。</p>"""
    if (root / "live-follow.mp4").is_file():
        html += ('<p>实时跟随用本地模拟服务连续回答两轮，真实工具读取合成历史。首轮定位主屏文章并切换到副屏，追问直接放大副屏消息，随后手动接管并恢复跟随。工具执行后，服务等待原生画面采样结束再答复。全程未触发回放。录屏使用预解码画面和采样时钟，时长不代表真实推理和解码耗时。</p>'
                 '<video controls muted preload="metadata" style="max-width:100%" src="live-follow.mp4"></video>')
    html += "<pre>" + escape("\n".join(problems)) + "</pre><main>" + "".join(cards) + "</main>"
    (root/"visual-summary.html").write_text(html, encoding="utf-8")
    if problems:
        raise SystemExit("\n".join(problems))
    print(f"{len(evidence)} native screenshot structural checks passed")


if __name__ == "__main__":
    main(Path(sys.argv[1]))
