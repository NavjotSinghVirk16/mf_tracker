//! PDFium extraction layer, based on the *design* of CASParser 1.5.0
//! parsers/extract.py and parsers/pageobj.py (MIT).
//! Uses the same PDF engine as upstream, via pdfium-render.
//! WARNING: upstream's low-level FPDFText_GetTextObject association and
//! stream-sequence merging are not yet reproduced. See README.
use pdfium_render::prelude::*;

pub const Y_LINE_TOL: f32 = 1.5;
pub const Y_BLOCK_TOL: f32 = 9.0;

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
}
impl Line {
    pub fn text(&self) -> String {
        let mut text = String::new();
        let mut last_x = None;
        for c in &self.chars {
            if let Some(x) = last_x {
                if c.x0 - x > 2.0 && !text.ends_with(' ') {
                    text.push(' ');
                }
            }
            text.push(c.value);
            last_x = Some(c.x1);
        }
        text
    }
    /// Divide text by dynamic x-coordinate boundaries, such as those inferred
    /// from the CAMS table heading. Boundaries must be sorted ascending.
    pub fn cells(&self, boundaries: &[f32]) -> Vec<String> {
        let mut cells = vec![String::new(); boundaries.len() + 1];
        for c in &self.chars {
            let i = boundaries.partition_point(|b| c.x0 >= *b);
            cells[i].push(c.value);
        }
        cells.into_iter().map(|x| x.trim().to_owned()).collect()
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

fn near_duplicate(a: &Atom, b: &Atom) -> bool {
    a.text == b.text
        && a.font == b.font
        && (a.x0 - b.x0).abs() < 1.0
        && (a.y0 - b.y0).abs() < 1.0
        && (a.x1 - b.x1).abs() < 1.0
}
/// Removes overlapping, identical text-show operations, notably the
/// doubled-date overlay seen in some KFintech PDFs.
pub fn deduplicate_atoms(mut atoms: Vec<Atom>) -> Vec<Atom> {
    let mut unique: Vec<Atom> = Vec::new();
    for a in atoms.drain(..) {
        if !unique.iter().any(|b| near_duplicate(&a, b)) {
            unique.push(a);
        }
    }
    unique
}
/// Groups chars by their visual top coordinate. Unlike source-stream order,
/// this is suitable for reconstructing CAMS tabular lines.
pub fn lines_from_atoms(atoms: &[Atom]) -> Vec<Line> {
    let mut chars: Vec<Char> = atoms
        .iter()
        .flat_map(|a| a.chars.iter().cloned())
        .filter(|c| !c.value.is_control())
        .collect();
    chars.sort_by(|a, b| b.y0.total_cmp(&a.y0).then(a.x0.total_cmp(&b.x0)));
    let mut lines: Vec<Line> = Vec::new();
    for c in chars {
        let i = lines
            .iter()
            .position(|line| (line.y - c.y0).abs() <= Y_LINE_TOL);
        if let Some(i) = i {
            lines[i].chars.push(c);
        } else {
            lines.push(Line {
                y: c.y0,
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

/// Loads encrypted PDFs from memory; no Python interpreter or Poppler process.
/// PDFium must be available through the pdfium-render binding configuration.
pub fn extract_pages(bytes: &[u8], password: Option<&str>) -> Result<Vec<Page>, String> {
    let pdfium = Pdfium::default();
    let document = pdfium
        .load_pdf_from_byte_slice(bytes, password)
        .map_err(|e| e.to_string())?;
    let mut pages = Vec::new();
    for (page_no, page) in document.pages().iter().enumerate() {
        let text = page.text().map_err(|e| e.to_string())?;
        let mut atoms = Vec::new();
        // Each PdfPageObject::Text is treated as one text-show atom.
        // This prevents interleaving two visually overprinted date strings.
        for (seq, object) in page.objects().iter().enumerate() {
            let Some(obj) = object.as_text_object() else {
                continue;
            };
            let chars = text.chars_for_object(obj).map_err(|e| e.to_string())?;
            let mut glyphs = Vec::new();
            for c in chars.iter() {
                let Some(value) = c.unicode_char() else {
                    continue;
                };
                let Ok(bounds) = c.loose_bounds() else {
                    continue;
                };
                glyphs.push(Char {
                    value,
                    x0: bounds.left().value,
                    x1: bounds.right().value,
                    y0: bounds.bottom().value,
                    y1: bounds.top().value,
                    font: c.font_name(),
                    atom: seq,
                });
            }
            if glyphs.is_empty() {
                continue;
            }
            let x0 = glyphs.iter().map(|c| c.x0).fold(f32::INFINITY, f32::min);
            let x1 = glyphs
                .iter()
                .map(|c| c.x1)
                .fold(f32::NEG_INFINITY, f32::max);
            let y0 = glyphs.iter().map(|c| c.y0).fold(f32::INFINITY, f32::min);
            let y1 = glyphs
                .iter()
                .map(|c| c.y1)
                .fold(f32::NEG_INFINITY, f32::max);
            let font = glyphs[0].font.clone();
            let text = glyphs.iter().map(|c| c.value).collect();
            atoms.push(Atom {
                text,
                font,
                x0,
                x1,
                y0,
                y1,
                stream_seq: seq,
                chars: glyphs,
            });
        }
        let atoms = deduplicate_atoms(atoms);
        let lines = lines_from_atoms(&atoms);
        pages.push(Page {
            number: page_no + 1,
            width: page.width().value,
            height: page.height().value,
            atoms,
            lines,
        });
    }
    Ok(pages)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn atom(s: &str, x: f32, y: f32, seq: usize) -> Atom {
        Atom {
            text: s.into(),
            font: "Helvetica".into(),
            x0: x,
            x1: x + 30.0,
            y0: y,
            y1: y + 8.0,
            stream_seq: seq,
            chars: s
                .chars()
                .enumerate()
                .map(|(i, value)| Char {
                    value,
                    x0: x + i as f32 * 5.0,
                    x1: x + (i + 1) as f32 * 5.0,
                    y0: y,
                    y1: y + 8.0,
                    font: "Helvetica".into(),
                    atom: seq,
                })
                .collect(),
        }
    }
    #[test]
    fn overlay_dedup() {
        assert_eq!(
            deduplicate_atoms(vec![
                atom("2026", 10.0, 20.0, 0),
                atom("2026", 10.0, 20.7, 1)
            ])
            .len(),
            1
        );
    }
    #[test]
    fn lines_and_columns() {
        let atoms = vec![
            atom("Date", 10.0, 100.0, 0),
            atom("Amount", 110.0, 100.0, 1),
            atom("Units", 220.0, 100.0, 2),
        ];
        let lines = lines_from_atoms(&atoms);
        assert_eq!(lines.len(), 1);
        assert_eq!(
            lines[0].cells(&[80.0, 180.0]),
            vec!["Date", "Amount", "Units"]
        );
    }
}
