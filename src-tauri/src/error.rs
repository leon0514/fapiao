//! 统一错误类型。

use serde::{Serialize, Serializer};

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("数据库错误：{0}")]
    Database(#[from] rusqlite::Error),
    #[error("PDF 处理失败：{0}")]
    Pdfium(String),
    #[error("文件读写失败：{0}")]
    Io(#[from] std::io::Error),
    #[error("图片处理失败：{0}")]
    Image(#[from] image::ImageError),
    #[error("数据格式错误：{0}")]
    Json(#[from] serde_json::Error),
    #[error("内部错误：{0}")]
    Internal(String),
    #[error("{0}")]
    User(String),
}

impl From<pdfium_render::prelude::PdfiumError> for AppError {
    fn from(error: pdfium_render::prelude::PdfiumError) -> Self {
        AppError::Pdfium(error.to_string())
    }
}

impl Serialize for AppError {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.to_string())
    }
}
