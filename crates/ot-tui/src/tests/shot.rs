//! A frame as a page, to look at in a browser.

use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier};
use std::fmt::Write;

fn css(color: Color, unset: &str) -> String {
    if let Color::Rgb(r, g, b) = color {
        format!("#{r:02x}{g:02x}{b:02x}")
    } else {
        unset.into()
    }
}

pub fn html(buffer: &Buffer, cursor: Option<(u16, u16)>) -> String {
    let mut out = String::from(
        "<!doctype html><meta charset=utf-8><style>body{margin:0;background:#070c12}#s{position:relative;font:16px/22px 'DejaVu Sans Mono',monospace;color:#dce5ef}i{position:absolute;height:22px;font-style:normal;white-space:pre;overflow:hidden;text-align:center}</style><div id=s style=\"",
    );
    let _ = write!(
        out,
        "width:{}px;height:{}px\">",
        f64::from(buffer.area.width) * 9.6,
        buffer.area.height * 22
    );
    for y in 0..buffer.area.height {
        let mut skip = 0;
        for x in 0..buffer.area.width {
            if skip > 0 {
                skip -= 1;
                continue;
            }
            let cell = &buffer[(x, y)];
            let wide = crate::ui::text::cells(cell.symbol()).max(1);
            skip = wide - 1;
            let mut style = format!(
                "left:{:.1}px;top:{}px;width:{:.1}px;color:{};background:{}",
                f64::from(x) * 9.6,
                y * 22,
                wide as f64 * 9.6 + 0.2,
                css(cell.fg, "#dce5ef"),
                css(cell.bg, "#070c12")
            );
            for (flag, rule) in [
                (Modifier::BOLD, ";font-weight:bold"),
                (Modifier::ITALIC, ";font-style:italic"),
                (Modifier::UNDERLINED, ";text-decoration:underline"),
                (Modifier::CROSSED_OUT, ";text-decoration:line-through"),
            ] {
                if cell.modifier.contains(flag) {
                    style += rule;
                }
            }
            if cursor == Some((x, y)) {
                style += ";box-shadow:inset 2px 0 #35d07f";
            }
            let text = cell.symbol().replace('&', "&amp;").replace('<', "&lt;");
            let _ = write!(out, "<i style=\"{style}\">{text}</i>");
        }
    }
    out + "</div>"
}
