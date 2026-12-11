//! 分析预览图的实际内容范围，用来推荐横向或纵向打印。

use crate::nativeprint::decode_preview_image;

const CONTENT_THRESHOLD: u8 = 238;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContentShape {
    pub width: u32,
    pub height: u32,
}

impl ContentShape {
    pub fn is_landscape(&self) -> bool {
        self.width > self.height
    }
}

/// 裁掉四周纯白留白后的内容尺寸。
pub fn content_shape(path: &str) -> Option<ContentShape> {
    let image = decode_preview_image(path)?;
    let (width, height) = image.dimensions();
    if width == 0 || height == 0 {
        return None;
    }

    let mut row_counts = vec![0u32; height as usize];
    let mut column_counts = vec![0u32; width as usize];

    for (y, row) in image.rows().enumerate() {
        for (x, pixel) in row.enumerate() {
            if pixel[0].min(pixel[1]).min(pixel[2]) < CONTENT_THRESHOLD {
                row_counts[y] += 1;
                column_counts[x] += 1;
            }
        }
    }

    let minimum_row = (width / 350).max(3);
    let minimum_column = (height / 350).max(3);
    let top = row_counts.iter().position(|count| *count >= minimum_row)?;
    let bottom = row_counts.iter().rposition(|count| *count >= minimum_row)?;
    let left = column_counts.iter().position(|count| *count >= minimum_column)?;
    let right = column_counts.iter().rposition(|count| *count >= minimum_column)?;

    Some(ContentShape {
        width: (right - left + 1) as u32,
        height: (bottom - top + 1) as u32,
    })
}

/// 整份文档的推荐方向：按内容总面积加权，横向内容更多则推荐横向。
pub fn suggest_landscape(previews: &[String]) -> bool {
    let mut landscape_area = 0u64;
    let mut portrait_area = 0u64;

    for path in previews {
        if let Some(shape) = content_shape(path) {
            let area = shape.width as u64 * shape.height as u64;
            if shape.is_landscape() {
                landscape_area += area;
            } else {
                portrait_area += area;
            }
        }
    }

    landscape_area > portrait_area
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_image(name: &str, width: u32, height: u32, content: (u32, u32, u32, u32)) -> String {
        let dir = std::env::temp_dir().join(format!(
            "fapiao-shape-{}-{}",
            std::process::id(),
            name
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let mut image = image::RgbImage::from_pixel(width, height, image::Rgb([255, 255, 255]));
        let (left, top, right, bottom) = content;
        for y in top..bottom {
            for x in left..right {
                image.put_pixel(x, y, image::Rgb([10, 10, 10]));
            }
        }
        let path = dir.join("page.jpg");
        image.save(&path).expect("save jpg");
        path.to_string_lossy().to_string()
    }

    #[test]
    fn detects_wide_content_on_tall_page() {
        let path = write_image("wide", 1000, 1400, (40, 100, 960, 520));
        let shape = content_shape(&path).expect("shape");
        assert!(shape.is_landscape(), "{shape:?}");
        assert!(suggest_landscape(&[path]));
    }

    #[test]
    fn detects_portrait_content() {
        let path = write_image("tall", 1000, 1400, (80, 60, 920, 1340));
        let shape = content_shape(&path).expect("shape");
        assert!(!shape.is_landscape(), "{shape:?}");
        assert!(!suggest_landscape(&[path]));
    }

    #[test]
    fn missing_preview_is_not_landscape() {
        assert!(content_shape("C:/definitely/missing.jpg").is_none());
        assert!(!suggest_landscape(&["C:/definitely/missing.jpg".to_string()]));
    }
}
