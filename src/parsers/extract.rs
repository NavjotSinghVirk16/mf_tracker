//! Self-calibrating PDFium extraction layer combining `page.text()?.chars()` (which
//! captures every rendered glyph including Form XObjects such as centered `*** Stamp Duty ***`
//! and `*** STT Paid ***` labels) with `page.objects()` rotated-text bounding-box exclusion
//! so 90-degree rotated margin watermarks are dropped without hardcoded coordinates.
use std::sync::{Mutex, MutexGuard};

use pdfium_render::prelude::*;

static PDFIUM_INSTANCE: Mutex<Option<Pdfium>> = Mutex::new(None);

fn get_pdfium() -> Result<MutexGuard<'static, Option<Pdfium>>, String> {
    let mut guard = PDFIUM_INSTANCE
        .lock()
        .map_err(|_| "PDFium lock poisoned".to_string())?;

    if guard.is_none() {
        let lib_dir = std::env::var("PDFIUM_LIB_DIR").unwrap_or_else(|_| "/app".to_string());
        let library_path = Pdfium::pdfium_platform_library_name_at_path(&lib_dir);
        let bindings = Pdfium::bind_to_library(&library_path)
            .map_err(|e| format!("Cannot load PDFium library at {:?}: {e}", library_path))?;
        *guard = Some(Pdfium::new(bindings));
    }

    Ok(guard)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Char {
    pub value: char,
    pub x0: f32,
    pub x1: f32,
    pub y0: f32,
    pub y1: f32,
    pub font: String,
    pub atom: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Atom {
    pub text: String,
    pub font: String,
    pub x0: f32,
    pub x1: f32,
    pub y0: f32,
    pub y1: f32,
    pub stream_seq: usize,
    pub chars: Vec<Char>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub chars: Vec<Char>,
    pub y: f32,
    pub height: f32,
}

impl Line {
    pub fn text(&self) -> String {
        let mut text = String::new();
        let mut last_x = None;
        let space_gap = 0.25 * self.height;
        for c in &self.chars {
            if let Some(x) = last_x {
                if c.x0 - x > space_gap && !text.ends_with(' ') {
                    text.push(' ');
                }
            }
            text.push(c.value);
            last_x = Some(c.x1);
        }
        text
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    pub number: usize,
    pub width: f32,
    pub height: f32,
    pub atoms: Vec<Atom>,
    pub lines: Vec<Line>,
}

fn near_duplicate_char(a: &Char, b: &Char) -> bool {
    let tol = 0.15 * (a.y1 - a.y0).abs().max(1.0);
    a.value == b.value
        && (a.x0 - b.x0).abs() < tol
        && (a.y0 - b.y0).abs() < tol
        && (a.x1 - b.x1).abs() < tol
}

/// Deduplicates overprinted identical glyphs (such as doubled-date strings in KFintech PDFs).
pub fn deduplicate_chars(mut chars: Vec<Char>) -> Vec<Char> {
    let mut unique: Vec<Char> = Vec::with_capacity(chars.len());
    for c in chars.drain(..) {
        if !unique
            .iter()
            .rev()
            .take(32)
            .any(|u| near_duplicate_char(&c, u))
        {
            unique.push(c);
        }
    }
    unique
}

/// Groups characters into horizontal lines using vertical midpoint `(y0 + y1) / 2`
/// within `0.45 * line_height` so sub-line baseline offsets stay on the exact same row.
pub fn lines_from_chars(mut chars: Vec<Char>) -> Vec<Line> {
    chars.retain(|c| !c.value.is_control());
    chars.sort_by(|a, b| {
        let mid_a = (a.y0 + a.y1) * 0.5;
        let mid_b = (b.y0 + b.y1) * 0.5;
        mid_b.total_cmp(&mid_a).then(a.x0.total_cmp(&b.x0))
    });

    let mut lines: Vec<Line> = Vec::new();
    for c in chars {
        let ch = (c.y1 - c.y0).abs().max(1.0);
        let mid_y = (c.y0 + c.y1) * 0.5;
        let idx = lines.iter().position(|line| {
            let tol = 0.45 * line.height.max(ch);
            (line.y - mid_y).abs() <= tol
        });
        if let Some(i) = idx {
            lines[i].chars.push(c);
            lines[i].height = lines[i].height.max(ch);
        } else {
            lines.push(Line {
                y: mid_y,
                height: ch,
                chars: vec![c],
            });
        }
    }

    for line in &mut lines {
        line.chars.sort_by(|a, b| a.x0.total_cmp(&b.x0));
    }
    lines.sort_by(|a, b| b.y.total_cmp(&a.y));
    lines
}

/// Extracts horizontal lines from an encrypted or unencrypted PDF in memory:
/// 1. Initializes PDFium library bindings once per process via `Mutex<Option<Pdfium>>`.
/// 2. Collects bounding boxes of rotated `PdfPageObject::Text` objects (`matrix.b() != 0 || matrix.c() != 0`)
///    so 90-degree vertical watermarks are identified from the PDF transformation matrix.
/// 3. Iterates `page.text()?.chars()` (which includes Form XObjects such as `*** Stamp Duty ***`
///    and `*** STT Paid ***` labels) and excludes any glyph inside a rotated watermark box.
pub fn extract_pages(bytes: &[u8], password: Option<&str>) -> Result<Vec<Page>, String> {
    let pdfium_guard = get_pdfium()?;
    let pdfium = pdfium_guard.as_ref().unwrap();
    let document = pdfium
        .load_pdf_from_byte_slice(bytes, password)
        .map_err(|e| e.to_string())?;

    let mut pages = Vec::new();
    for (page_no, page) in document.pages().iter().enumerate() {
        let page_width = page.width().value;
        let page_height = page.height().value;
        let text = page.text().map_err(|e| e.to_string())?;

        // 1. Collect bounding boxes of rotated text objects (e.g., vertical margin watermarks)
        let mut rotated_boxes: Vec<(f32, f32, f32, f32)> = Vec::new();
        for object in page.objects().iter() {
            let Some(obj) = object.as_text_object() else {
                continue;
            };
            if let Ok(matrix) = obj.matrix() {
                if matrix.b().abs() > 1e-3 || matrix.c().abs() > 1e-3 {
                    if let Ok(b) = obj.bounds() {
                        rotated_boxes.push((
                            b.left().value,
                            b.bottom().value,
                            b.right().value,
                            b.top().value,
                        ));
                    }
                }
            }
        }

        // 2. Read all page characters (including Form XObjects) and skip rotated watermark glyphs
        let mut glyphs = Vec::new();
        for (seq, c) in text.chars().iter().enumerate() {
            let Some(value) = c.unicode_char() else {
                continue;
            };
            let Ok(bounds) = c.loose_bounds() else {
                continue;
            };
            let x0 = bounds.left().value;
            let y0 = bounds.bottom().value;
            let x1 = bounds.right().value;
            let y1 = bounds.top().value;
            let cx = (x0 + x1) * 0.5;
            let cy = (y0 + y1) * 0.5;

            let in_rotated = rotated_boxes
                .iter()
                .any(|&(rx0, ry0, rx1, ry1)| cx >= rx0 && cx <= rx1 && cy >= ry0 && cy <= ry1);
            if in_rotated {
                continue;
            }

            glyphs.push(Char {
                value,
                x0,
                x1,
                y0,
                y1,
                font: c.font_name(),
                atom: seq,
            });
        }

        let unique_glyphs = deduplicate_chars(glyphs);
        let lines = lines_from_chars(unique_glyphs);
        pages.push(Page {
            number: page_no + 1,
            width: page_width,
            height: page_height,
            atoms: Vec::new(),
            lines,
        });
    }
    Ok(pages)
}
