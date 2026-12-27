use rust_xlsxwriter::{Color, Format, FormatAlign, FormatBorder};

pub(super) struct SheetFormats {
    pub hdr_folio: Format,
    pub hdr_isin: Format,
    pub hdr_fund: Format,
    pub subhdr: Format,
    pub date: Format,
    pub currency: Format,
    pub units: Format,
    pub nav: Format,
    pub gain_pos: Format,
    pub gain_neg: Format,
    pub pct: Format,
    pub text: Format,
}

impl SheetFormats {
    pub fn build() -> Self {
        let (bg_dark, bg_hdr, bg_sub, border) = (Color::RGB(0x16181D), Color::RGB(0x232730), Color::RGB(0x2C313C), Color::RGB(0x3E4451));
        let (txt_light, txt_muted, txt_green, txt_red) = (Color::RGB(0xE6E9EF), Color::RGB(0xA6ACCD), Color::RGB(0x4ADE80), Color::RGB(0xF87171));
        let base_hdr = |sz, col, bg| Format::new().set_bold().set_font_size(sz).set_font_color(col).set_background_color(bg).set_align(FormatAlign::Center).set_align(FormatAlign::VerticalCenter).set_border(FormatBorder::Thin).set_border_color(border);
        let base_num = |col, fmt| Format::new().set_font_size(10).set_font_color(col).set_background_color(bg_dark).set_num_format(fmt).set_border(FormatBorder::Thin).set_border_color(border);
        Self {
            hdr_folio: base_hdr(10, txt_muted, bg_hdr),
            hdr_isin: base_hdr(10, txt_light, bg_hdr),
            hdr_fund: base_hdr(11, Color::White, bg_sub).set_text_wrap(),
            subhdr: base_hdr(10, Color::White, bg_sub).set_text_wrap(),
            date: Format::new().set_font_size(10).set_font_color(txt_light).set_background_color(bg_dark).set_align(FormatAlign::Center).set_border(FormatBorder::Thin).set_border_color(border),
            currency: base_num(txt_light, "#,##,##0.00;(#,##,##0.00);\"-\""),
            units: base_num(txt_light, "#,##0.000;(#,##0.000);\"-\""),
            nav: base_num(txt_muted, "#,##0.0000;(#,##0.0000);\"-\""),
            gain_pos: base_num(txt_green, "#,##,##0.00;(#,##,##0.00);\"-\""),
            gain_neg: base_num(txt_red, "#,##,##0.00;(#,##,##0.00);\"-\""),
            pct: base_num(txt_light, "0.0%"),
            text: Format::new().set_font_size(10).set_font_color(txt_muted).set_background_color(bg_dark).set_align(FormatAlign::Center).set_border(FormatBorder::Thin).set_border_color(border),
        }
    }
}

pub(super) fn col_idx_to_excel_letters(mut col: u16) -> String {
    let mut chars = Vec::new();
    loop {
        chars.push((b'A' + (col % 26) as u8) as char);
        if col < 26 { break; }
        col = (col / 26) - 1;
    }
    chars.into_iter().rev().collect()
}

#[inline]
pub(super) fn round2(val: f64) -> f64 {
    let r = (val * 100.0).round() / 100.0;
    if r.abs() < 0.005 { 0.0 } else { r }
}

#[inline]
pub(super) fn round4(val: f64) -> f64 {
    let r = (val * 10000.0).round() / 10000.0;
    if r.abs() < 0.00005 { 0.0 } else { r }
}
