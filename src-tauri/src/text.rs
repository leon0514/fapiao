//! PDF 文本层重建：把带坐标的字符还原成可视行与词，供字段解析使用。

use pdfium_render::prelude::{PdfPage, PdfiumError};

#[derive(Debug, Clone)]
pub struct TextWord {
    pub text: String,
    pub left: f32,
    pub right: f32,
    pub bottom: f32,
    pub top: f32,
}

impl TextWord {
    pub fn center_x(&self) -> f32 {
        (self.left + self.right) / 2.0
    }

    pub fn center_y(&self) -> f32 {
        (self.bottom + self.top) / 2.0
    }

    pub fn width(&self) -> f32 {
        (self.right - self.left).max(0.0)
    }
}

#[derive(Debug, Clone)]
pub struct TextLine {
    pub words: Vec<TextWord>,
    pub compact: String,
    pub text: String,
    pub left: f32,
    pub right: f32,
    pub bottom: f32,
    pub top: f32,
}

impl TextLine {
    pub fn center_y(&self) -> f32 {
        (self.bottom + self.top) / 2.0
    }

    pub fn width(&self) -> f32 {
        (self.right - self.left).max(0.0)
    }
}

#[derive(Debug, Clone, Default)]
pub struct PageLayout {
    pub width: f32,
    pub lines: Vec<TextLine>,
    pub text: String,
    pub compact: String,
}

#[derive(Debug, Clone, Default)]
pub struct DocumentText {
    pub pages: Vec<PageLayout>,
    /// 所有页面的可视行（按页面顺序）。
    pub lines: Vec<TextLine>,
    /// 保留换行的可读文本。
    pub text: String,
    /// 去掉行内空白的紧凑文本，便于关键词/正则匹配。
    pub compact: String,
    pub char_count: usize,
    pub unicode_error_count: usize,
}

impl DocumentText {
    pub fn is_empty(&self) -> bool {
        self.char_count == 0
    }

    /// 测试辅助：用纯文本行构造文档（无坐标信息）。
    #[cfg(test)]
    pub fn from_lines(lines: &[&str]) -> Self {
        let mut out = Vec::new();
        let mut all = Vec::new();
        for (index, raw) in lines.iter().enumerate() {
            let text = raw.to_string();
            let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
            let y = 800.0 - index as f32 * 14.0;
            let line = TextLine {
                words: vec![TextWord {
                    text: text.clone(),
                    left: 0.0,
                    right: 500.0,
                    bottom: y,
                    top: y + 10.0,
                }],
                compact,
                text,
                left: 0.0,
                right: 500.0,
                bottom: y,
                top: y + 10.0,
            };
            out.push(line.clone());
            all.push(line);
        }
        let page = PageLayout {
            width: 595.0,
            lines: out,
            text: lines.join("\n"),
            compact: all
                .iter()
                .map(|line| line.compact.clone())
                .collect::<Vec<_>>()
                .join("\n"),
        };
        Self {
            text: page.text.clone(),
            compact: page.compact.clone(),
            lines: all,
            pages: vec![page],
            char_count: lines.iter().map(|line| line.chars().count()).sum(),
            unicode_error_count: 0,
        }
    }
}

#[derive(Debug, Clone)]
struct Glyph {
    ch: char,
    left: f32,
    right: f32,
    bottom: f32,
    top: f32,
}

impl Glyph {
    fn center_y(&self) -> f32 {
        (self.bottom + self.top) / 2.0
    }

    fn height(&self) -> f32 {
        (self.top - self.bottom).max(1.0)
    }
}

#[derive(Debug)]
struct LineBuilder {
    glyphs: Vec<Glyph>,
    center_y: f32,
    height: f32,
}

impl LineBuilder {
    fn new(glyph: Glyph) -> Self {
        Self {
            center_y: glyph.center_y(),
            height: glyph.height(),
            glyphs: vec![glyph],
        }
    }

    fn accepts(&self, glyph: &Glyph) -> bool {
        let tolerance = self.height.max(glyph.height()) * 0.55;
        (self.center_y - glyph.center_y()).abs() <= tolerance
    }

    fn add(&mut self, glyph: Glyph) {
        self.center_y = (self.center_y * self.glyphs.len() as f32 + glyph.center_y())
            / (self.glyphs.len() + 1) as f32;
        self.height = self.height.max(glyph.height());
        self.glyphs.push(glyph);
    }

    fn finish(mut self) -> TextLine {
        self.glyphs
            .sort_by(|a, b| a.left.partial_cmp(&b.left).unwrap_or(std::cmp::Ordering::Equal));

        let mut words: Vec<TextWord> = Vec::new();
        let mut current = String::new();
        let mut left = 0.0;
        let mut right = 0.0;
        let mut bottom = 0.0;
        let mut top = 0.0;
        let mut previous_right: Option<f32> = None;

        let flush = |current: &mut String,
                     words: &mut Vec<TextWord>,
                     left: f32,
                     right: f32,
                     bottom: f32,
                     top: f32| {
            if !current.is_empty() {
                words.push(TextWord {
                    text: std::mem::take(current),
                    left,
                    right,
                    bottom,
                    top,
                });
            }
        };

        for glyph in &self.glyphs {
            let split = match previous_right {
                Some(prev) => glyph.left - prev > glyph.height() * 0.32,
                None => true,
            };
            if split {
                flush(&mut current, &mut words, left, right, bottom, top);
                left = glyph.left;
                right = glyph.right;
                bottom = glyph.bottom;
                top = glyph.top;
                current.push(glyph.ch);
            } else {
                current.push(glyph.ch);
                right = right.max(glyph.right);
                bottom = bottom.min(glyph.bottom);
                top = top.max(glyph.top);
            }
            previous_right = Some(glyph.right);
        }
        flush(&mut current, &mut words, left, right, bottom, top);

        let line_left = words
            .iter()
            .fold(f32::MAX, |acc, word| acc.min(word.left));
        let line_right = words
            .iter()
            .fold(f32::MIN, |acc, word| acc.max(word.right));
        let line_bottom = words
            .iter()
            .fold(f32::MAX, |acc, word| acc.min(word.bottom));
        let line_top = words
            .iter()
            .fold(f32::MIN, |acc, word| acc.max(word.top));
        let compact: String = words.iter().map(|word| word.text.as_str()).collect();

        let line = TextLine {
            text: words
                .iter()
                .map(|word| word.text.as_str())
                .collect::<Vec<_>>()
                .join(" "),
            compact,
            words,
            left: if line_left.is_finite() { line_left } else { 0.0 },
            right: if line_right.is_finite() { line_right } else { 0.0 },
            bottom: if line_bottom.is_finite() { line_bottom } else { 0.0 },
            top: if line_top.is_finite() { line_top } else { 0.0 },
        };
        line
    }
}

/// 从 PDFium 页面提取带坐标的文本布局，同时返回无法映射的字符数。
pub fn extract_page_layout(page: &PdfPage) -> Result<(PageLayout, usize), PdfiumError> {
    let text = page.text()?;
    let page_width = page.width().value;

    let mut glyphs = Vec::new();
    let mut unicode_errors = 0usize;

    for character in text.chars().iter() {
        let ch = match character.unicode_char() {
            Some(ch) => ch,
            None => {
                unicode_errors += 1;
                continue;
            }
        };
        if ch == '\0' || ch.is_whitespace() || ch.is_control() {
            continue;
        }
        let bounds = character
            .loose_bounds()
            .or_else(|_| character.tight_bounds());
        let bounds = match bounds {
            Ok(bounds) => bounds,
            Err(_) => continue,
        };
        glyphs.push(Glyph {
            ch,
            left: bounds.left().value,
            right: bounds.right().value,
            bottom: bounds.bottom().value,
            top: bounds.top().value,
        });
    }

    // 按纵向位置排序，再按行聚类；随后在行内按 x 排序，得到可视阅读顺序。
    glyphs.sort_by(|a, b| {
        b.center_y()
            .partial_cmp(&a.center_y())
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(
                a.left
                    .partial_cmp(&b.left)
                    .unwrap_or(std::cmp::Ordering::Equal),
            )
    });

    let mut builders: Vec<LineBuilder> = Vec::new();
    for glyph in glyphs {
        let mut best: Option<(usize, f32)> = None;
        for (index, line) in builders.iter().enumerate() {
            if line.accepts(&glyph) {
                let distance = (line.center_y - glyph.center_y()).abs();
                if best.map(|(_, current)| distance < current).unwrap_or(true) {
                    best = Some((index, distance));
                }
            }
        }
        match best {
            Some((index, _)) => builders[index].add(glyph),
            None => builders.push(LineBuilder::new(glyph)),
        }
    }

    let mut lines: Vec<TextLine> = builders.into_iter().map(|line| line.finish()).collect();
    lines.sort_by(|a, b| {
        b.center_y()
            .partial_cmp(&a.center_y())
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(
                a.left
                    .partial_cmp(&b.left)
                    .unwrap_or(std::cmp::Ordering::Equal),
            )
    });

    let mut layout = PageLayout {
        width: page_width,
        text: lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        compact: lines
            .iter()
            .map(|line| line.compact.as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        lines,
    };
    layout.lines.retain(|line| !line.compact.is_empty());

    Ok((layout, unicode_errors))
}
