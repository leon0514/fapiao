//! PDFium 封装：文本层提取与逐页 JPG 渲染。

use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};

use image::codecs::jpeg::JpegEncoder;
use image::{ExtendedColorType, ImageEncoder};
use pdfium_render::prelude::*;

use crate::error::AppError;
use crate::text::{extract_page_layout, DocumentText, PageLayout};

const RENDER_DPI: f32 = 160.0;
const MAX_RENDER_DIMENSION: i32 = 2600;
const JPEG_QUALITY: u8 = 86;

const PRINT_DPI: f32 = 300.0;
const MAX_PRINT_DIMENSION: i32 = 3800;

pub fn bind_pdfium(path: &Path) -> Result<Pdfium, AppError> {
    let bindings = Pdfium::bind_to_library(path)
        .map_err(|error| AppError::Pdfium(format!("无法加载 PDFium 引擎（{}）：{error}", path.display())))?;
    Ok(Pdfium::new(bindings))
}

pub struct ExtractedPdf {
    pub text: DocumentText,
    pub page_count: usize,
}

pub fn extract_document(pdfium: &Pdfium, path: &Path) -> Result<ExtractedPdf, AppError> {
    let document = pdfium.load_pdf_from_file(path, None)?;
    let page_count = document.pages().len() as usize;

    let mut pages: Vec<PageLayout> = Vec::with_capacity(page_count);
    let mut unicode_errors = 0usize;
    let mut char_count = 0usize;

    for index in 0..page_count {
        let page = match document.pages().get(index as i32) {
            Ok(page) => page,
            Err(_) => continue,
        };
        if let Ok((layout, errors)) = extract_page_layout(&page) {
            char_count += layout.lines.iter().map(|line| line.compact.chars().count()).sum::<usize>();
            unicode_errors += errors;
            pages.push(layout);
        }
    }

    let text = pages
        .iter()
        .map(|page| page.text.as_str())
        .collect::<Vec<_>>()
        .join("\n\n");
    let compact = pages
        .iter()
        .map(|page| page.compact.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let lines = pages
        .iter()
        .flat_map(|page| page.lines.iter().cloned())
        .collect();

    Ok(ExtractedPdf {
        text: DocumentText {
            pages,
            lines,
            text,
            compact,
            char_count,
            unicode_error_count: unicode_errors,
        },
        page_count,
    })
}

pub struct RenderOutcome {
    pub page_count: usize,
    pub previews: Vec<PathBuf>,
    pub errors: Vec<String>,
}

/// 将 PDF 每一页渲染为 JPG，原 PDF 不做任何修改。
pub fn render_pages_to_jpeg(
    pdfium: &Pdfium,
    pdf_path: &Path,
    output_dir: &Path,
) -> Result<RenderOutcome, AppError> {
    std::fs::create_dir_all(output_dir)?;

    let document = pdfium.load_pdf_from_file(pdf_path, None)?;
    let page_count = document.pages().len() as usize;
    let scale = RENDER_DPI / 72.0;

    let mut previews = Vec::new();
    let mut errors = Vec::new();

    for index in 0..page_count {
        let page = match document.pages().get(index as i32) {
            Ok(page) => page,
            Err(error) => {
                errors.push(format!("第 {} 页无法读取：{error}", index + 1));
                continue;
            }
        };

        let config = PdfRenderConfig::new()
            .scale_page_by_factor(scale)
            .set_maximum_width(MAX_RENDER_DIMENSION)
            .set_maximum_height(MAX_RENDER_DIMENSION)
            .use_print_quality(true)
            .render_form_data(true);

        let bitmap = match page.render_with_config(&config) {
            Ok(bitmap) => bitmap,
            Err(error) => {
                errors.push(format!("第 {} 页渲染失败：{error}", index + 1));
                continue;
            }
        };

        let image = match bitmap.as_image() {
            Ok(image) => image,
            Err(error) => {
                errors.push(format!("第 {} 页转换图片失败：{error}", index + 1));
                continue;
            }
        };

        let path = output_dir.join(format!("page-{:03}.jpg", index + 1));
        if let Err(error) = write_jpeg(&image, &path) {
            errors.push(format!("第 {} 页保存 JPG 失败：{error}", index + 1));
            continue;
        }
        previews.push(path);
    }

    if page_count > 0 && previews.is_empty() {
        return Err(AppError::Pdfium(format!(
            "PDF 共 {page_count} 页，但没有页面能渲染为 JPG：{}",
            errors.join("；")
        )));
    }

    Ok(RenderOutcome {
        page_count,
        previews,
        errors,
    })
}

/// 以打印分辨率逐页渲染，页面图像通过回调交给打印任务，避免整份文档驻留内存。
pub fn render_pages_for_print(
    pdfium: &Pdfium,
    pdf_path: &Path,
    mut on_page: impl FnMut(image::RgbImage) -> Result<(), AppError>,
) -> Result<usize, AppError> {
    let document = pdfium.load_pdf_from_file(pdf_path, None)?;
    let page_count = document.pages().len();
    if page_count <= 0 {
        return Err(AppError::User("PDF 没有可打印的页面".to_string()));
    }

    let config = PdfRenderConfig::new()
        .scale_page_by_factor(PRINT_DPI / 72.0)
        .set_maximum_width(MAX_PRINT_DIMENSION)
        .set_maximum_height(MAX_PRINT_DIMENSION)
        .use_print_quality(true)
        .render_form_data(true);

    let mut printed = 0usize;
    for index in 0..page_count {
        let page = document
            .pages()
            .get(index)
            .map_err(|error| AppError::Pdfium(format!("读取第 {} 页失败：{error}", index + 1)))?;
        let bitmap = page.render_with_config(&config).map_err(|error| {
            AppError::Pdfium(format!("渲染第 {} 页失败：{error}", index + 1))
        })?;
        let image = bitmap.as_image()?.to_rgb8();
        on_page(image)?;
        printed += 1;
    }

    Ok(printed)
}

fn write_jpeg(image: &image::DynamicImage, path: &Path) -> Result<(), AppError> {
    let rgb = image.to_rgb8();
    let file = File::create(path)?;
    let writer = BufWriter::new(file);
    let encoder = JpegEncoder::new_with_quality(writer, JPEG_QUALITY);
    encoder.write_image(
        rgb.as_raw(),
        rgb.width(),
        rgb.height(),
        ExtendedColorType::Rgb8,
    )?;
    Ok(())
}
