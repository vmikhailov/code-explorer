"""
Generate 5 minimalist dark-mode charts for the Token-Savings Myth Study blog post.
Matches the exact native card surface (#0f1524) and typography of benchmarking-ai-code-graphs.md.
Reads directly from master_summary.json, exp0_summary.json, and ce 2.6 pilot scorecards.
"""
from __future__ import annotations

import json
import pathlib
from typing import Any
from PIL import Image, ImageDraw, ImageFont

STUDY_DIR = pathlib.Path(__file__).resolve().parent.parent
SUMMARY_PATH = STUDY_DIR / "results" / "master_summary.json"
OUT_DIR = pathlib.Path(r"c:\Work\CodeExplorer\code-explorer-site\og")

BG = "#0f1524"
TRACK_FILL = "#090d16"
TRACK_BORDER = "#1e293b"
GREEN_FILL = "#10b981"
GREEN_TEXT = "#34d399"
GREEN_REF_FILL = "#0f3a32"
GREEN_REF_BORDER = "#10b981"
SLATE_FILL = "#475978"
TEXT_WHITE = "#f1f5f9"
TEXT_MUTED = "#8b9bb4"
TEXT_SUB = "#94a3b8"

FONT_SANS_BOLD = r"C:\Windows\Fonts\segoeuib.ttf"
FONT_SANS_REG = r"C:\Windows\Fonts\segoeui.ttf"
FONT_MONO_BOLD = r"C:\Windows\Fonts\consolab.ttf"
FONT_MONO_REG = r"C:\Windows\Fonts\consola.ttf"


def load_font(path: str, size: int) -> ImageFont.FreeTypeFont:
    return ImageFont.truetype(path, size)


def draw_bar_chart(
    out_path: pathlib.Path,
    title: str,
    axis_note: str,
    legend_items: list[tuple[str, str, str | None]],  # (label, fill, optional_border)
    rows: list[dict[str, Any]],
    max_val: float,
    width: int = 1280,
) -> None:
    """Render a crisp 2x-supersampled horizontal bar chart matching bench8 visual grammar."""
    S = 2  # 2x supersampling for razor-sharp rounded rects and text
    pad_x = 44
    pad_top = 34
    pad_bot = 36
    header_h = 84
    row_h = 92
    height = pad_top + header_h + len(rows) * row_h + pad_bot

    img = Image.new("RGB", (width * S, height * S), BG)
    draw = ImageDraw.Draw(img)

    f_title = load_font(FONT_SANS_BOLD, 28 * S)
    f_note = load_font(FONT_MONO_REG, 17 * S)
    f_legend = load_font(FONT_SANS_REG, 16 * S)
    f_label = load_font(FONT_SANS_BOLD, 20 * S)
    f_sub = load_font(FONT_SANS_REG, 15 * S)
    f_val = load_font(FONT_MONO_BOLD, 22 * S)
    f_mult = load_font(FONT_MONO_REG, 15 * S)

    # Header: title (left) + axis_note (right)
    y = pad_top
    draw.text((pad_x * S, y * S), title, font=f_title, fill=TEXT_WHITE)
    note_w = draw.textlength(axis_note, font=f_note)
    draw.text((width * S - pad_x * S - note_w, (y + 6) * S), axis_note, font=f_note, fill=TEXT_MUTED)

    # Legend row
    ly = y + 48
    lx = pad_x * S
    box = 14 * S
    for lbl, fill, border in legend_items:
        draw.rounded_rectangle(
            [lx, (ly + 3) * S, lx + box, (ly + 3) * S + box],
            radius=4 * S,
            fill=fill,
            outline=border if border else fill,
            width=2 * S if border else 0,
        )
        lx += box + 10 * S
        draw.text((lx, ly * S), lbl, font=f_legend, fill=TEXT_SUB)
        lx += draw.textlength(lbl, font=f_legend) + 28 * S

    # Column geometry
    left_col_w = 340
    right_col_w = 220
    bar_x0 = pad_x + left_col_w
    bar_x1 = width - pad_x - right_col_w - 20
    bar_max_w = bar_x1 - bar_x0
    bar_h = 34

    ry = pad_top + header_h + 12
    for row in rows:
        style = row.get("style", "slate")  # green | green_ref | slate
        label_color = GREEN_TEXT if style in ("green", "green_ref") else TEXT_WHITE
        val_color = GREEN_TEXT if style in ("green", "green_ref") else TEXT_WHITE

        # Left label + sublabel
        draw.text((pad_x * S, ry * S), row["label"], font=f_label, fill=label_color)
        draw.text((pad_x * S, (ry + 30) * S), row["sublabel"], font=f_sub, fill=TEXT_MUTED)

        # Bar track
        by0 = ry + 10
        by1 = by0 + bar_h
        draw.rounded_rectangle(
            [bar_x0 * S, by0 * S, bar_x1 * S, by1 * S],
            radius=6 * S,
            fill=TRACK_FILL,
            outline=TRACK_BORDER,
            width=1 * S,
        )

        # Active bar fill
        frac = max(0.02, min(1.0, row["value"] / max(1e-9, max_val)))
        bw = max(14, int(bar_max_w * frac))
        if style == "green":
            draw.rounded_rectangle(
                [bar_x0 * S, by0 * S, (bar_x0 + bw) * S, by1 * S],
                radius=6 * S,
                fill=GREEN_FILL,
            )
        elif style == "green_ref":
            draw.rounded_rectangle(
                [bar_x0 * S, by0 * S, (bar_x0 + bw) * S, by1 * S],
                radius=6 * S,
                fill=GREEN_REF_FILL,
                outline=GREEN_REF_BORDER,
                width=2 * S,
            )
        else:
            draw.rounded_rectangle(
                [bar_x0 * S, by0 * S, (bar_x0 + bw) * S, by1 * S],
                radius=6 * S,
                fill=SLATE_FILL,
            )

        # Right value + multiplier
        v_txt = row["value_str"]
        m_txt = row["right_sub"]
        vw = draw.textlength(v_txt, font=f_val)
        mw = draw.textlength(m_txt, font=f_mult)
        rx = (width - pad_x) * S
        draw.text((rx - vw, (ry + 1) * S), v_txt, font=f_val, fill=val_color)
        draw.text((rx - mw, (ry + 32) * S), m_txt, font=f_mult, fill=TEXT_MUTED)

        ry += row_h

    final = img.resize((width, height), Image.Resampling.LANCZOS)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    final.save(out_path, format="PNG", optimize=True)
    print(f"Wrote {out_path} ({width}x{height})")


def load_pilot_c2(folder: str) -> dict[str, Any]:
    root = STUDY_DIR / folder / "gemini-4-neon-medium" / "C2_discovery"
    rs = [json.loads(p.read_text(encoding="utf-8")) for p in sorted(root.rglob("scorecard.json"))]
    n = len(rs)
    cl = sum(1 for r in rs if r["grade"]["clean_solution"])
    tot_usd = sum(r["tokens"]["cost_usd_actual"] for r in rs)
    rec = sum(r["grade"]["recall"] for r in rs) / n * 100.0
    f1 = sum(r["grade"]["f1"] for r in rs) / n * 100.0
    return {
        "n": n,
        "clean": cl,
        "avg_usd": tot_usd / n,
        "eff_usd": tot_usd / cl if cl else float("inf"),
        "recall": rec,
        "f1": f1,
    }


def main() -> None:
    s = json.loads(SUMMARY_PATH.read_text(encoding="utf-8"))
    grand = s["main_combined_totals_by_arm"]
    c4 = s["main_combined_by_class_arm"]["C4_brownfield"]
    exp0 = s["exp0"]["eager_mcp_probes"]

    # 1. Overall Effective Cost per Clean Solution (64 runs/arm, 2 models)
    best_eff = grand["ce"]["eff_usd_per_clean"]
    order_1 = [
        ("ce", "CodeExplorer", "green"),
        ("bare", "Bare (ripgrep)", "slate"),
        ("graphify", "Graphify", "slate"),
        ("cbm", "CBM", "slate"),
    ]
    rows_1 = []
    for key, name, style in order_1:
        g = grand[key]
        ratio = g["eff_usd_per_clean"] / best_eff
        rsub = "1.00x (lowest)" if key == "ce" else f"{ratio:.2f}x higher"
        rows_1.append({
            "label": name,
            "sublabel": f"{g['clean']}/64 clean ({g['clean_pct']:.1f}%) · ${g['total_usd']:.2f} raw",
            "value": g["eff_usd_per_clean"],
            "value_str": f"${g['eff_usd_per_clean']:.3f}",
            "right_sub": rsub,
            "style": style,
        })
    draw_bar_chart(
        OUT_DIR / "token-myth-1-overall-cost.png",
        "Effective Cost per Clean Solution (All 4 Classes, 2 Models)",
        "lower is better · cached API USD",
        [("CodeExplorer", GREEN_FILL, None), ("Bare & other code graphs", SLATE_FILL, None)],
        rows_1,
        max_val=max(r["value"] for r in rows_1) * 1.05,
    )

    # 2. C4 Brownfield Clean Rate (16 runs/arm, 2 models)
    c4_claude = s["main_by_model_class_arm"]["claude-sonnet-5-5-medium"]["C4_brownfield"]
    c4_gemini = s["main_by_model_class_arm"]["gemini-4-neon-medium"]["C4_brownfield"]
    rows_2 = []
    for key, name, style in [
        ("ce", "CodeExplorer", "green"),
        ("bare", "Bare (ripgrep)", "slate"),
        ("graphify", "Graphify", "slate"),
        ("cbm", "CBM", "slate"),
    ]:
        g = c4[key]
        viols = c4_claude[key]["total_net_new_violations"] + c4_gemini[key]["total_net_new_violations"]
        rows_2.append({
            "label": name,
            "sublabel": f"{g['clean']}/16 clean · {viols} net-new arch violations",
            "value": g["clean_pct"],
            "value_str": f"{g['clean_pct']:.1f}%",
            "right_sub": f"${g['eff_usd_per_clean']:.3f} / clean",
            "style": style,
        })
    draw_bar_chart(
        OUT_DIR / "token-myth-2-brownfield-c4.png",
        "Brownfield Features (C4): Architectural Clean Rate",
        "higher is better · 16 runs per arm",
        [("CodeExplorer", GREEN_FILL, None), ("Bare & other code graphs", SLATE_FILL, None)],
        rows_2,
        max_val=100.0,
    )

    # 3. Exp 0: Eager MCP Schema Payload (tools/list)
    ce_cod = exp0["ce_coding"]
    ce_full = exp0["ce_full_v2"]
    ce_old = exp0["ce"]
    gr_0 = exp0["graphify"]
    cbm_0 = exp0["cbm"]
    base_kb = ce_cod["tools_list_bytes"] / 1024.0
    rows_3 = [
        {
            "label": "CodeExplorer (coding)",
            "sublabel": f"{ce_cod['tool_count']} tools · {ce_cod['mcp_cold_init_ms']:.0f} ms cold init",
            "value": ce_cod["tools_list_bytes"] / 1024.0,
            "value_str": f"{ce_cod['tools_list_bytes']/1024:.1f} KB",
            "right_sub": f"1.0x (~{ce_cod['tools_list_est_tokens']:,} tok)",
            "style": "green",
        },
        {
            "label": "Graphify",
            "sublabel": f"{gr_0['tool_count']} tools · 32–43 s cold init",
            "value": gr_0["tools_list_bytes"] / 1024.0,
            "value_str": f"{gr_0['tools_list_bytes']/1024:.1f} KB",
            "right_sub": f"{(gr_0['tools_list_bytes']/1024)/base_kb:.1f}x (~{gr_0['tools_list_est_tokens']:,} tok)",
            "style": "slate",
        },
        {
            "label": "CodeExplorer (full ref)",
            "sublabel": f"{ce_full['tool_count']} tools · 16 ms cold init",
            "value": ce_full["tools_list_bytes"] / 1024.0,
            "value_str": f"{ce_full['tools_list_bytes']/1024:.1f} KB",
            "right_sub": f"{(ce_full['tools_list_bytes']/1024)/base_kb:.1f}x (~{ce_full['tools_list_est_tokens']:,} tok)",
            "style": "green_ref",
        },
        {
            "label": "CBM",
            "sublabel": f"{cbm_0['tool_count']} tools · {cbm_0['mcp_cold_init_ms']/1000:.1f} s cold init",
            "value": cbm_0["tools_list_bytes"] / 1024.0,
            "value_str": f"{cbm_0['tools_list_bytes']/1024:.1f} KB",
            "right_sub": f"{(cbm_0['tools_list_bytes']/1024)/base_kb:.1f}x (~{cbm_0['tools_list_est_tokens']:,} tok)",
            "style": "slate",
        },
        {
            "label": "CodeExplorer (pre-opt)",
            "sublabel": f"{ce_old['tool_count']} tools · {ce_old['mcp_cold_init_ms']:.0f} ms cold init",
            "value": ce_old["tools_list_bytes"] / 1024.0,
            "value_str": f"{ce_old['tools_list_bytes']/1024:.1f} KB",
            "right_sub": f"{(ce_old['tools_list_bytes']/1024)/base_kb:.1f}x (~{ce_old['tools_list_est_tokens']:,} tok)",
            "style": "slate",
        },
    ]
    draw_bar_chart(
        OUT_DIR / "token-myth-3-schema-tax.png",
        "MCP Schema Payload (Eager tools/list Size)",
        "lower is better · bytes per turn",
        [
            ("CodeExplorer (default coding)", GREEN_FILL, None),
            ("CodeExplorer (full profile ref)", GREEN_REF_FILL, GREEN_REF_BORDER),
            ("Other servers & pre-opt", SLATE_FILL, None),
        ],
        rows_3,
        max_val=max(r["value"] for r in rows_3) * 1.05,
    )

    # 4. Exp 6 (No-Ripgrep) on Gemini C2 Discovery: Cost Explosion vs Bare
    gem_c2_main = s["main_by_model_class_arm"]["gemini-4-neon-medium"]["C2_discovery"]
    gem_c2_norg = s["norg_by_model_class_arm"]["gemini-4-neon-medium"]["C2_discovery"]
    bare_c2_avg = gem_c2_main["bare"]["avg_usd"]
    rows_4 = [
        {
            "label": "Bare (ripgrep ref)",
            "sublabel": f"{gem_c2_main['bare']['clean']}/8 clean · {gem_c2_main['bare']['avg_reads']:.1f} avg reads",
            "value": bare_c2_avg,
            "value_str": f"${bare_c2_avg:.3f}",
            "right_sub": "1.00x (baseline)",
            "style": "slate",
        },
        {
            "label": "CBM (no-rg)",
            "sublabel": f"{gem_c2_norg['cbm']['clean']}/4 clean · {gem_c2_norg['cbm']['avg_reads']:.1f} avg reads",
            "value": gem_c2_norg["cbm"]["avg_usd"],
            "value_str": f"${gem_c2_norg['cbm']['avg_usd']:.3f}",
            "right_sub": f"{gem_c2_norg['cbm']['avg_usd']/bare_c2_avg:.2f}x cost",
            "style": "slate",
        },
        {
            "label": "CodeExplorer (no-rg)",
            "sublabel": f"{gem_c2_norg['ce']['clean']}/4 clean · {gem_c2_norg['ce']['avg_reads']:.1f} avg reads",
            "value": gem_c2_norg["ce"]["avg_usd"],
            "value_str": f"${gem_c2_norg['ce']['avg_usd']:.3f}",
            "right_sub": f"{gem_c2_norg['ce']['avg_usd']/bare_c2_avg:.2f}x cost",
            "style": "green_ref",
        },
        {
            "label": "Graphify (no-rg)",
            "sublabel": f"{gem_c2_norg['graphify']['clean']}/4 clean · {gem_c2_norg['graphify']['avg_reads']:.1f} avg reads",
            "value": gem_c2_norg["graphify"]["avg_usd"],
            "value_str": f"${gem_c2_norg['graphify']['avg_usd']:.3f}",
            "right_sub": f"{gem_c2_norg['graphify']['avg_usd']/bare_c2_avg:.2f}x cost",
            "style": "slate",
        },
    ]
    draw_bar_chart(
        OUT_DIR / "token-myth-4-norg-c2-cost.png",
        "Discovery Without ripgrep (Exp 6 · C2 · Gemini)",
        "lower is better · avg USD per task",
        [
            ("CodeExplorer (pre-graph_grep)", GREEN_REF_FILL, GREEN_REF_BORDER),
            ("Bare reference & other graphs", SLATE_FILL, None),
        ],
        rows_4,
        max_val=max(r["value"] for r in rows_4) * 1.05,
    )

    # 5. Follow-up Pilot: CodeExplorer v2.6 graph_grep on Gemini C2 Discovery (Effective Cost / Clean)
    p_main = load_pilot_c2("results_ce26_pilot")
    p_norg = load_pilot_c2("results_ce26_pilot_no_rg")
    bare_eff = gem_c2_main["bare"]["eff_usd_per_clean"]
    ce25_main_eff = gem_c2_main["ce"]["eff_usd_per_clean"]
    ce25_norg_eff = gem_c2_norg["ce"]["eff_usd_per_clean"]
    rows_5 = [
        {
            "label": "CodeExplorer v2.6 (main)",
            "sublabel": f"{p_main['clean']}/4 clean · ${p_main['avg_usd']:.3f} avg · {p_main['f1']:.1f}% F1",
            "value": p_main["eff_usd"],
            "value_str": f"${p_main['eff_usd']:.3f}",
            "right_sub": f"{p_main['eff_usd']/bare_eff:.2f}x vs bare",
            "style": "green",
        },
        {
            "label": "Bare (ripgrep ref)",
            "sublabel": f"{gem_c2_main['bare']['clean']}/8 clean · ${bare_c2_avg:.3f} avg · 96.6% F1",
            "value": bare_eff,
            "value_str": f"${bare_eff:.3f}",
            "right_sub": "1.00x (baseline)",
            "style": "slate",
        },
        {
            "label": "CodeExplorer v2.5.11 (main)",
            "sublabel": f"{gem_c2_main['ce']['clean']}/8 clean · ${gem_c2_main['ce']['avg_usd']:.3f} avg · 96.6% F1",
            "value": ce25_main_eff,
            "value_str": f"${ce25_main_eff:.3f}",
            "right_sub": f"{ce25_main_eff/bare_eff:.2f}x vs bare",
            "style": "green_ref",
        },
        {
            "label": "CodeExplorer v2.6 (no-rg)",
            "sublabel": f"{p_norg['clean']}/4 clean · {p_norg['recall']:.0f}% Recall · {p_norg['f1']:.1f}% F1",
            "value": p_norg["eff_usd"],
            "value_str": f"${p_norg['eff_usd']:.3f}",
            "right_sub": f"{p_norg['eff_usd']/bare_eff:.2f}x (0 rg)",
            "style": "green",
        },
        {
            "label": "CodeExplorer v2.5.11 (no-rg)",
            "sublabel": f"{gem_c2_norg['ce']['clean']}/4 clean · 75% Recall · 71.6% F1",
            "value": ce25_norg_eff,
            "value_str": f"${ce25_norg_eff:.3f}",
            "right_sub": f"{ce25_norg_eff/bare_eff:.2f}x (0 rg)",
            "style": "green_ref",
        },
    ]
    draw_bar_chart(
        OUT_DIR / "token-myth-5-ce26-graph-grep.png",
        "Follow-Up Pilot: graph_grep on C2 Discovery (Gemini)",
        "lower is better · effective USD / clean",
        [
            ("CodeExplorer v2.6 (graph_grep)", GREEN_FILL, None),
            ("CodeExplorer v2.5.11 (previous)", GREEN_REF_FILL, GREEN_REF_BORDER),
            ("Bare reference", SLATE_FILL, None),
        ],
        rows_5,
        max_val=max(r["value"] for r in rows_5) * 1.05,
    )


if __name__ == "__main__":
    main()
