#!/usr/bin/env python3
"""Builds crates/compose/res/icons.ttf: the few icons Smooth draws, out of Microsoft's Fluent UI System Icons (MIT),
under the numbers that they have in the icon font of Windows.

    pip install fonttools
    python3 icons.py <folder with FluentSystemIcons-{Regular,Filled}.{ttf,json}> icons.ttf
"""
import json, sys
from fontTools.fontBuilder import FontBuilder
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTFont

ICONS = {
    0xE713: "settings", 0xE721: "search", 0xE72C: "arrow_clockwise", 0xEB5E: "wifi_4", 0xE872: "wifi_4", 0xE873: "wifi_3", 0xE874: "wifi_2",
    0xE701: "wifi_1", 0xE839: "plug_connected", 0xF384: "globe_off", 0xE702: "bluetooth", 0xE992: "speaker_0", 0xE993: "speaker_1",
    0xE994: "speaker_1", 0xE995: "speaker_2", 0xE74F: "speaker_mute", 0xE7E8: "power", 0xE72E: "lock_closed", 0xE708: "weather_moon",
    0xE777: "arrow_counterclockwise", 0xF3B1: "sign_out", 0xF5B0: "play!", 0xF8AE: "pause!", 0xF8AD: "next!", 0xF8AC: "previous!",
    0xEA8F: "alert", 0xE787: "calendar_ltr", 0xE710: "add", 0xE896: "arrow_download", 0xE74D: "delete", 0xE718: "pin", 0xE77A: "pin_off",
    0xE711: "dismiss", 0xE73E: "checkmark", 0xE76C: "chevron_right", 0xE76B: "chevron_left", 0xE70D: "chevron_down", 0xE70E: "chevron_up",
    0xE72B: "arrow_left", 0xE8B7: "folder", 0xE8A5: "document", 0xE774: "globe", 0xE8EF: "calculator", 0xE8C8: "copy", 0xE8C6: "cut",
    0xE77F: "clipboard_paste", 0xE722: "camera", 0xE720: "mic", 0xE706: "weather_sunny", 0xF08C: "dark_theme", 0xE916: "timer",
    0xE823: "clock", 0xE950: "developer_board", 0xEEA0: "ram", 0xEDA2: "hard_drive", 0xE968: "virtual_network", 0xE7F6: "headphones",
    0xE7F5: "speaker_box", 0xE765: "keyboard", 0xE77B: "person", 0xE771: "paint_brush", 0xE71D: "apps_list", 0xE946: "info",
    0xE71B: "link", 0xEA18: "shield", 0xE8B9: "image", 0xE8D2: "text_t", 0xE712: "more_horizontal", 0xEC0A: "leaf_one",
    0xEC4A: "top_speed", 0xE943: "code", 0xE80F: "home", 0xED1A: "eye_off", 0xE8A7: "open", 0xF272: "target",
    0xE9D5: "task_list_square_ltr", 0xF0E3: "clipboard", 0xE945: "flash", 0xE7F4: "desktop", 0xE707: "location", 0xEC15: "cast",
    0xEF3C: "eyedropper", 0xE776: "accessibility", 0xE70F: "edit", 0xE8D7: "key", 0xE71A: "stop",
}
ICONS |= {0xE850 + i: f"battery_{i}" for i in range(10)} | {0xE83F: "battery_10"}
ICONS |= {c: f"battery_charge_{i}" for i, c in enumerate([*range(0xE85A, 0xE863), 0xE83E, 0xEA93])}

src, out = sys.argv[1:]
fonts = {k: (TTFont(f"{src}/FluentSystemIcons-{n}.ttf"), json.load(open(f"{src}/FluentSystemIcons-{n}.json"))) for k, n in [("", "Regular"), ("!", "Filled")]}
UPEM, glyphs, cmap = 1000, {".notdef": TTGlyphPen(None).glyph()}, {}
for code, name in sorted(ICONS.items()):
    style = "!" if name.endswith("!") else ""
    font, names = fonts[style]
    name = name.rstrip("!")
    size = next(s for s in (20, 24, 16) if f"ic_fluent_{name}_{s}_{'filled' if style else 'regular'}" in names)
    g = font.getBestCmap()[names[f"ic_fluent_{name}_{size}_{'filled' if style else 'regular'}"]]
    set_, em = font.getGlyphSet(), font["head"].unitsPerEm
    # The drawings leave a rim of a tenth all around that those of Windows do not have.
    k = UPEM / set_[g].width * 1.12
    base = font["hhea"].descent
    mid = (font["hhea"].ascent + base) / 2
    pen = TTGlyphPen(None)
    set_[g].draw(TransformPen(pen, (k, 0, 0, k, UPEM / 2 - set_[g].width / 2 * k, UPEM / 2 - mid * k)))
    n = f"u{code:04X}"
    glyphs[n], cmap[code] = pen.glyph(), n
fb = FontBuilder(UPEM)
fb.setupGlyphOrder(list(glyphs))
fb.setupCharacterMap(cmap)
fb.setupGlyf(glyphs)
fb.setupHorizontalMetrics({n: (UPEM, 0) for n in glyphs})
fb.setupHorizontalHeader(ascent=UPEM, descent=0)
fb.setupNameTable({"familyName": "Smooth Icons", "styleName": "Regular", "licenseDescription": "Fluent UI System Icons, Copyright (c) 2020 Microsoft Corporation, MIT"})
fb.setupOS2()
fb.setupPost(keepGlyphNames=False)
fb.save(out)
g = fb.font["glyf"]
for c in (0xE713, 0xE76C, 0xE850, 0xF5B0): x = g[cmap[c]]; print(hex(c), x.xMin, x.yMin, x.xMax, x.yMax)
