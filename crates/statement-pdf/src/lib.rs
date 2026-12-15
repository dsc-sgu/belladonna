//! Извлечение текста из горизонтальных строк и колонок банковской выписки.

use std::path::Path;

pub use pdf_extract::OutputError as Error;
use pdf_extract::{Document, MediaBox, OutputDev, Transform};

/// Читает текст в порядке строк на странице. Колонки разделены несколькими пробелами.
/// Скан без текстового слоя не распознаётся.
///
/// # Errors
/// Возвращает ошибку, если файл не удалось открыть, расшифровать или разобрать.
pub fn read_text(path: impl AsRef<Path>) -> Result<String, Error> {
    Ok(read_pages(path)?.concat())
}

/// Извлекает текст как [`read_text`], сохраняя границы страниц и пустые страницы.
/// Это позволяет отличить колонтитулы от продолжения ячейки.
///
/// # Errors
/// Возвращает ошибку, если файл не удалось открыть, расшифровать или разобрать.
pub fn read_pages(path: impl AsRef<Path>) -> Result<Vec<String>, Error> {
    let mut document = Document::load(path)?;
    if document.is_encrypted() {
        document.decrypt("")?;
    }
    let mut layout = Layout::default();
    pdf_extract::output_doc(&document, &mut layout)?;
    Ok(layout.pages)
}

struct Glyph {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    text: String,
}

#[derive(Default)]
struct Layout {
    page: Vec<Glyph>,
    pages: Vec<String>,
}

impl OutputDev for Layout {
    fn begin_page(
        &mut self,
        _: u32,
        _: &MediaBox,
        _: Option<(f64, f64, f64, f64)>,
    ) -> Result<(), Error> {
        Ok(())
    }
    fn begin_word(&mut self) -> Result<(), Error> {
        Ok(())
    }
    fn end_word(&mut self) -> Result<(), Error> {
        Ok(())
    }
    fn end_line(&mut self) -> Result<(), Error> {
        Ok(())
    }

    fn output_character(
        &mut self,
        transform: &Transform,
        width: f64,
        _: f64,
        size: f64,
        text: &str,
    ) -> Result<(), Error> {
        let glyph = Glyph {
            x: transform.m31,
            y: -transform.m32,
            width: width * size * transform.m11,
            height: (size * transform.m22).abs(),
            text: text.to_owned(),
        };
        if ![glyph.x, glyph.y, glyph.width, glyph.height]
            .into_iter()
            .all(f64::is_finite)
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "Некорректные координаты символа в PDF",
            )
            .into());
        }
        self.page.push(glyph);
        Ok(())
    }

    fn end_page(&mut self) -> Result<(), Error> {
        self.page.sort_by(|a, b| a.y.total_cmp(&b.y));
        let mut text = String::new();
        let mut rest = self.page.as_mut_slice();
        while let Some(first) = rest.first() {
            // Базовые линии символов одной строки могут не совпадать.
            let bottom = first.y + 0.25 * first.height;
            let count = rest.partition_point(|g| g.y <= bottom);
            let (line, next) = rest.split_at_mut(count);
            line.sort_by(|a, b| a.x.total_cmp(&b.x));
            write_line(&mut text, line);
            rest = next;
        }
        self.pages.push(text);
        self.page.clear();
        Ok(())
    }
}

fn write_line(text: &mut String, line: &[Glyph]) {
    let mut right = None;
    for glyph in line {
        if let Some(previous) = right {
            // Отступы измеряем в долях высоты шрифта, а не в координатах страницы.
            let gap = glyph.x - previous;
            if gap > 0.65 * glyph.height {
                text.push_str("    ");
            } else if gap > 0.16 * glyph.height && !text.ends_with(' ') {
                text.push(' ');
            }
        }
        text.push_str(&glyph.text);
        right = Some(glyph.x + glyph.width);
    }
    text.push('\n');
}
