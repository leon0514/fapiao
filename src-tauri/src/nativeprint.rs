//! 使用进程内 Windows GDI 直接打印位图页面，不调用任何外部程序。

use crate::error::AppError;

pub fn list_printers() -> Result<(Vec<String>, Option<String>), AppError> {
    #[cfg(windows)]
    {
        imp::list_printers()
    }
    #[cfg(not(windows))]
    {
        Err(AppError::User("当前系统不支持直接打印".to_string()))
    }
}

/// 计算页面在可打印区域内的居中矩形（单位：设备像素）。
pub fn fit_rect(
    image_width: u32,
    image_height: u32,
    area_width: i32,
    area_height: i32,
) -> (i32, i32, i32, i32) {
    if image_width == 0 || image_height == 0 || area_width <= 0 || area_height <= 0 {
        return (0, 0, 0, 0);
    }
    let scale = (area_width as f64 / image_width as f64)
        .min(area_height as f64 / image_height as f64);
    let width = ((image_width as f64 * scale).round() as i32).max(1);
    let height = ((image_height as f64 * scale).round() as i32).max(1);
    let x = (area_width - width) / 2;
    let y = (area_height - height) / 2;
    (x, y, width, height)
}

/// 打印参数：纸张方向、彩色／黑白、单面／双面。
#[derive(Debug, Clone, Copy, Default)]
pub struct PrintOptions {
    pub landscape: bool,
    /// `None` 表示沿用打印机驱动的默认设置。
    pub color: Option<bool>,
    pub duplex: Option<bool>,
}

/// 驱动实际接受的设置，用于发现「选了双面却按单面打印」这类静默降级。
#[derive(Debug, Clone, Copy, Default)]
pub struct AppliedOptions {
    pub color: Option<bool>,
    pub duplex: Option<bool>,
}

/// 一次打印任务：一个单据 = 一个打印作业，逐页绘制以控制内存占用。
pub struct PrintSession {
    #[cfg(windows)]
    inner: imp::Session,
    #[cfg(not(windows))]
    _unused: (),
}

impl PrintSession {
    pub fn open(
        printer: Option<&str>,
        document_name: &str,
        options: PrintOptions,
    ) -> Result<Self, AppError> {
        #[cfg(windows)]
        {
            Ok(Self {
                inner: imp::Session::open(printer, document_name, options)?,
            })
        }
        #[cfg(not(windows))]
        {
            let _ = (printer, document_name, options);
            Err(AppError::User("当前系统不支持直接打印".to_string()))
        }
    }

    pub fn add_page(&mut self, image: &image::RgbImage) -> Result<(), AppError> {
        #[cfg(windows)]
        {
            self.inner.add_page(image)
        }
        #[cfg(not(windows))]
        {
            let _ = image;
            Ok(())
        }
    }

    pub fn applied_options(&self) -> AppliedOptions {
        #[cfg(windows)]
        {
            self.inner.applied()
        }
        #[cfg(not(windows))]
        {
            AppliedOptions::default()
        }
    }

    pub fn finish(self) -> Result<(), AppError> {
        #[cfg(windows)]
        {
            self.inner.finish()
        }
        #[cfg(not(windows))]
        {
            Ok(())
        }
    }
}

pub fn decode_preview_image(path: &str) -> Option<image::RgbImage> {
    let bytes = std::fs::read(path).ok()?;
    image::load_from_memory(&bytes)
        .ok()
        .map(|image| image.to_rgb8())
}

#[cfg(windows)]
mod imp {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    use image::RgbImage;
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{
        CreateDCW, DeleteDC, GetDeviceCaps, SetBrushOrgEx, SetStretchBltMode, StretchDIBits,
        BITMAPINFO, BITMAPINFOHEADER, BI_RGB, COLORONCOLOR, DEVMODEW, DIB_RGB_COLORS,
        DMORIENT_LANDSCAPE, DMORIENT_PORTRAIT, DMPAPER_A4, DM_COLOR, DM_DUPLEX, DM_ORIENTATION,
        DM_PAPERSIZE, DMCOLOR_COLOR, DMCOLOR_MONOCHROME, DMDUP_SIMPLEX, DMDUP_VERTICAL, HALFTONE,
        HDC, HORZRES, SRCCOPY, VERTRES,
    };
    use windows::Win32::Graphics::Printing::{
        ClosePrinter, DocumentPropertiesW, EnumPrintersW, GetDefaultPrinterW, OpenPrinterW,
        PRINTER_ENUM_CONNECTIONS, PRINTER_ENUM_LOCAL, PRINTER_HANDLE, PRINTER_INFO_4W,
    };
    use windows::Win32::Storage::Xps::{AbortDoc, EndDoc, EndPage, StartDocW, StartPage, DOCINFOW};

    use super::fit_rect;
    use crate::error::AppError;
    use crate::nativeprint::{AppliedOptions, PrintOptions};

    const DM_IN_BUFFER: u32 = 8;
    const DM_OUT_BUFFER: u32 = 2;

    pub(super) fn to_wide(value: &str) -> Vec<u16> {
        OsStr::new(value)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    pub fn list_printers() -> Result<(Vec<String>, Option<String>), AppError> {
        let mut needed = 0u32;
        let mut returned = 0u32;
        let flags = PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS;

        let _ = unsafe {
            EnumPrintersW(flags, PCWSTR::null(), 4, None, &mut needed, &mut returned)
        };

        let mut names = Vec::new();
        if needed > 0 {
            let mut buffer = vec![0u8; needed as usize];
            unsafe {
                EnumPrintersW(
                    flags,
                    PCWSTR::null(),
                    4,
                    Some(&mut buffer),
                    &mut needed,
                    &mut returned,
                )
                .map_err(|error| AppError::User(format!("读取打印机列表失败：{error}")))?;
            }

            let entries = buffer.as_ptr() as *const PRINTER_INFO_4W;
            for index in 0..returned as usize {
                let info = unsafe { &*entries.add(index) };
                if info.pPrinterName.is_null() {
                    continue;
                }
                let name = unsafe { info.pPrinterName.to_string() }.unwrap_or_default();
                if !name.is_empty() && !names.contains(&name) {
                    names.push(name);
                }
            }
        }

        names.sort();
        Ok((names, default_printer()))
    }

    pub fn default_printer() -> Option<String> {
        let mut size = 0u32;
        unsafe {
            let _ = GetDefaultPrinterW(None, &mut size);
        }
        if size == 0 {
            return None;
        }
        let mut buffer = vec![0u16; size as usize];
        let ok = unsafe { GetDefaultPrinterW(Some(PWSTR(buffer.as_mut_ptr())), &mut size) };
        if !ok.as_bool() {
            return None;
        }
        let end = buffer.iter().position(|ch| *ch == 0).unwrap_or(buffer.len());
        let name = String::from_utf16_lossy(&buffer[..end]);
        if name.is_empty() {
            None
        } else {
            Some(name)
        }
    }

    /// 一次 DEVMODE 尝试：纸张、方向、色彩、单双面。
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(super) struct DevmodeAttempt {
        pub(super) paper: Option<i16>,
        pub(super) orientation: i16,
        pub(super) color: Option<bool>,
        pub(super) duplex: Option<bool>,
    }

    /// 生成尝试顺序：先保留全部请求项，再逐步退回驱动能接受的组合。
    pub(super) fn devmode_attempts(options: PrintOptions) -> Vec<DevmodeAttempt> {
        let orientation = if options.landscape {
            DMORIENT_LANDSCAPE as i16
        } else {
            DMORIENT_PORTRAIT as i16
        };

        let mut features: Vec<(Option<bool>, Option<bool>)> = Vec::new();
        for keep_color in [true, false] {
            for keep_duplex in [true, false] {
                let combo = (
                    if keep_color { options.color } else { None },
                    if keep_duplex { options.duplex } else { None },
                );
                if !features.contains(&combo) {
                    features.push(combo);
                }
            }
        }

        let mut attempts = Vec::new();
        for paper in [Some(DMPAPER_A4 as i16), None] {
            for (color, duplex) in &features {
                attempts.push(DevmodeAttempt {
                    paper,
                    orientation,
                    color: *color,
                    duplex: *duplex,
                });
            }
        }
        attempts
    }

    pub(super) fn apply_devmode(devmode: &mut DEVMODEW, attempt: DevmodeAttempt) {        let mut fields = DM_ORIENTATION;
        devmode.Anonymous1.Anonymous1.dmOrientation = attempt.orientation;
        if let Some(paper) = attempt.paper {
            fields |= DM_PAPERSIZE;
            devmode.Anonymous1.Anonymous1.dmPaperSize = paper;
        }
        if let Some(color) = attempt.color {
            fields |= DM_COLOR;
            devmode.dmColor = if color { DMCOLOR_COLOR } else { DMCOLOR_MONOCHROME };
        }
        if let Some(duplex) = attempt.duplex {
            fields |= DM_DUPLEX;
            devmode.dmDuplex = if duplex { DMDUP_VERTICAL } else { DMDUP_SIMPLEX };
        }
        devmode.dmFields = fields;
    }

    /// 申请打印机 DEVMODE，设置纸张方向、色彩与单双面（优先 A4，不支持时沿用驱动默认纸张）。
    pub(super) fn build_devmode(name_wide: &[u16], options: PrintOptions) -> Option<Vec<u8>> {
        let name_ptr = PCWSTR(name_wide.as_ptr());
        let mut handle = PRINTER_HANDLE::default();
        unsafe {
            OpenPrinterW(name_ptr, &mut handle, None).ok()?;
        }

        let result = (|| {
            let size = unsafe {
                DocumentPropertiesW(
                    Some(HWND(std::ptr::null_mut())),
                    handle,
                    name_ptr,
                    None,
                    None,
                    0,
                )
            };
            if size <= 0 {
                return None;
            }

            let mut base = vec![0u8; size as usize];
            let base_ptr = base.as_mut_ptr() as *mut DEVMODEW;
            let read = unsafe {
                DocumentPropertiesW(
                    Some(HWND(std::ptr::null_mut())),
                    handle,
                    name_ptr,
                    Some(base_ptr),
                    None,
                    DM_OUT_BUFFER,
                )
            };
            if read < 0 {
                return None;
            }

            for attempt in devmode_attempts(options) {
                let mut buffer = base.clone();
                let devmode_ptr = buffer.as_mut_ptr() as *mut DEVMODEW;
                unsafe {
                    apply_devmode(&mut *devmode_ptr, attempt);
                }

                let write = unsafe {
                    DocumentPropertiesW(
                        Some(HWND(std::ptr::null_mut())),
                        handle,
                        name_ptr,
                        Some(devmode_ptr),
                        Some(devmode_ptr as *const DEVMODEW),
                        DM_IN_BUFFER | DM_OUT_BUFFER,
                    )
                };
                if write >= 0 {
                    return Some(buffer);
                }
            }

            Some(base)
        })();

        unsafe {
            let _ = ClosePrinter(handle);
        }
        result
    }

    /// 读出 DEVMODE 中驱动最终接受的色彩与单双面设置。
    pub(super) fn read_applied_options(bytes: &[u8]) -> AppliedOptions {
        let devmode = unsafe { &*(bytes.as_ptr() as *const DEVMODEW) };
        AppliedOptions {
            color: if devmode.dmFields.0 & DM_COLOR.0 != 0 {
                Some(devmode.dmColor == DMCOLOR_COLOR)
            } else {
                None
            },
            duplex: if devmode.dmFields.0 & DM_DUPLEX.0 != 0 {
                Some(devmode.dmDuplex == DMDUP_VERTICAL)
            } else {
                None
            },
        }
    }

    /// 把整张 DIB 拉伸绘制到目标矩形（不含模式设置）。
    pub(super) fn draw_dib_region(
        hdc: HDC,
        image: &RgbImage,
        dest_x: i32,
        dest_y: i32,
        dest_width: i32,
        dest_height: i32,
    ) -> Result<(), AppError> {
        if dest_width <= 0 || dest_height <= 0 {
            return Ok(());
        }

        // GDI 的 24 位 DIB 每行按 4 字节对齐，且像素顺序是 BGR（RgbImage 是 RGB）。
        // 例如 595pt 页面在 300 DPI 下宽 2479 像素，一行 7437 字节，必须补到 7440 字节，
        // 否则 GDI 会按对齐后的步长读取，导致图像错位甚至 StretchDIBits 失败。
        let width = image.width() as usize;
        let height = image.height() as usize;
        let stride = (width * 3 + 3) & !3;
        let mut bgr = vec![0u8; stride * height];
        for (row_index, row) in image.as_raw().chunks_exact(width * 3).enumerate() {
            let row_start = row_index * stride;
            for (column_index, pixel) in row.chunks_exact(3).enumerate() {
                let offset = row_start + column_index * 3;
                bgr[offset] = pixel[2];
                bgr[offset + 1] = pixel[1];
                bgr[offset + 2] = pixel[0];
            }
        }

        let mut info = BITMAPINFO::default();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: image.width() as i32,
            biHeight: -(image.height() as i32),
            biPlanes: 1,
            biBitCount: 24,
            biCompression: BI_RGB.0,
            biSizeImage: (stride * height) as u32,
            ..Default::default()
        };

        let drawn = unsafe {
            StretchDIBits(
                hdc,
                dest_x,
                dest_y,
                dest_width,
                dest_height,
                0,
                0,
                image.width() as i32,
                image.height() as i32,
                Some(bgr.as_ptr() as *const core::ffi::c_void),
                &info,
                DIB_RGB_COLORS,
                SRCCOPY,
            )
        };
        if drawn <= 0 {
            let code = unsafe { windows::Win32::Foundation::GetLastError() };
            return Err(AppError::User(format!(
                "图像绘制到打印机失败（错误码 {}）",
                code.0
            )));
        }
        Ok(())
    }

    /// 分带绘制：把整页切成若干条横向条带分别输出，避免驱动一次处理超大位图。
    fn draw_image_banded(
        hdc: HDC,
        image: &RgbImage,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
    ) -> Result<(), AppError> {
        const BANDS: u32 = 16;
        let mut failure: Option<AppError> = None;

        for index in 0..BANDS {
            let source_top = image.height() * index / BANDS;
            let source_bottom = image.height() * (index + 1) / BANDS;
            if source_bottom <= source_top {
                continue;
            }
            let dest_top = y + height * index as i32 / BANDS as i32;
            let dest_bottom = y + height * (index as i32 + 1) / BANDS as i32;
            let strip = image::imageops::crop_imm(
                image,
                0,
                source_top,
                image.width(),
                source_bottom - source_top,
            )
            .to_image();

            unsafe {
                let _ = SetBrushOrgEx(hdc, 0, -dest_top, None);
            }
            if let Err(error) =
                draw_dib_region(hdc, &strip, x, dest_top, width, dest_bottom - dest_top)
            {
                failure = Some(error);
            }
        }

        match failure {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    /// 把一页位图按等比缩放居中绘制到给定设备上下文。
    pub(super) fn draw_image_centered(
        hdc: HDC,
        image: &RgbImage,
        area_width: i32,
        area_height: i32,
    ) -> Result<(), AppError> {
        let (x, y, width, height) = fit_rect(image.width(), image.height(), area_width, area_height);
        if width <= 0 || height <= 0 {
            return Err(AppError::User("页面尺寸无效，无法打印".to_string()));
        }

        unsafe {
            SetStretchBltMode(hdc, HALFTONE);
            let _ = SetBrushOrgEx(hdc, 0, 0, None);
        }
        if draw_dib_region(hdc, image, x, y, width, height).is_ok() {
            return Ok(());
        }

        // 部分驱动无法一次拉伸整页（尤其 300 DPI 的大图），依次退回居中采样与分带绘制。
        unsafe {
            SetStretchBltMode(hdc, COLORONCOLOR);
            let _ = SetBrushOrgEx(hdc, 0, 0, None);
        }
        if draw_dib_region(hdc, image, x, y, width, height).is_ok() {
            return Ok(());
        }

        unsafe {
            SetStretchBltMode(hdc, HALFTONE);
        }
        draw_image_banded(hdc, image, x, y, width, height)
    }

    pub(super) fn create_dc(name_wide: &[u16], devmode: &[u8]) -> HDC {
        unsafe {
            CreateDCW(
                PCWSTR::null(),
                PCWSTR(name_wide.as_ptr()),
                PCWSTR::null(),
                Some(devmode.as_ptr() as *const DEVMODEW),
            )
        }
    }

    pub struct Session {
        hdc: HDC,
        printer: String,
        paper_width: i32,
        paper_height: i32,
        started: bool,
        finished: bool,
        document: String,
        applied: AppliedOptions,
    }

    impl Session {
        pub fn open(
            printer: Option<&str>,
            document_name: &str,
            options: PrintOptions,
        ) -> Result<Self, AppError> {
            let printer = match printer.map(str::trim).filter(|name| !name.is_empty()) {
                Some(name) => name.to_string(),
                None => default_printer().ok_or_else(|| {
                    AppError::User("未找到默认打印机，请先在系统中添加打印机".to_string())
                })?,
            };

            let name_wide = to_wide(&printer);
            let devmode = build_devmode(&name_wide, options)
                .ok_or_else(|| AppError::User(format!("无法读取打印机「{printer}」的配置")))?;
            let applied = read_applied_options(&devmode);

            let hdc = create_dc(&name_wide, &devmode);
            if hdc.0.is_null() {
                return Err(AppError::User(format!("无法连接到打印机「{printer}」")));
            }

            let paper_width = unsafe { GetDeviceCaps(Some(hdc), HORZRES) };
            let paper_height = unsafe { GetDeviceCaps(Some(hdc), VERTRES) };
            if paper_width <= 0 || paper_height <= 0 {
                unsafe {
                    let _ = DeleteDC(hdc);
                }
                return Err(AppError::User("打印机返回的纸张尺寸无效".to_string()));
            }

            let doc_name = to_wide(document_name);
            let doc_info = DOCINFOW {
                cbSize: std::mem::size_of::<DOCINFOW>() as i32,
                lpszDocName: PCWSTR(doc_name.as_ptr()),
                lpszOutput: PCWSTR::null(),
                lpszDatatype: PCWSTR::null(),
                fwType: 0,
            };

            let started = unsafe { StartDocW(hdc, &doc_info) } > 0;
            if !started {
                unsafe {
                    let _ = DeleteDC(hdc);
                }
                return Err(AppError::User(
                    "打印机拒绝打印任务（StartDoc 失败），请检查打印机状态".to_string(),
                ));
            }

            Ok(Self {
                hdc,
                printer,
                paper_width,
                paper_height,
                started: true,
                finished: false,
                document: document_name.to_string(),
                applied,
            })
        }

        pub fn applied(&self) -> AppliedOptions {
            self.applied
        }

        pub fn add_page(&mut self, image: &RgbImage) -> Result<(), AppError> {
            if image.width() == 0 || image.height() == 0 {
                return Ok(());
            }
            if unsafe { StartPage(self.hdc) } <= 0 {
                return Err(AppError::User("无法开始打印页面（StartPage 失败）".to_string()));
            }
            draw_image_centered(self.hdc, image, self.paper_width, self.paper_height)?;

            if unsafe { EndPage(self.hdc) } <= 0 {
                return Err(AppError::User("页面提交失败（EndPage）".to_string()));
            }
            Ok(())
        }

        pub fn finish(mut self) -> Result<(), AppError> {
            self.finished = true;
            let ended = unsafe { EndDoc(self.hdc) };
            unsafe {
                let _ = DeleteDC(self.hdc);
            }
            self.hdc = HDC(std::ptr::null_mut());
            if ended <= 0 {
                return Err(AppError::User(format!(
                    "打印任务提交失败（EndDoc）：{}",
                    self.document
                )));
            }
            let _ = &self.printer;
            Ok(())
        }
    }

    impl Drop for Session {
        fn drop(&mut self) {
            if !self.hdc.0.is_null() {
                if self.started && !self.finished {
                    unsafe {
                        let _ = AbortDoc(self.hdc);
                    }
                }
                unsafe {
                    let _ = DeleteDC(self.hdc);
                }
            }
        }
    }

    /// 测试辅助：探测某台打印机在指定方向下的可打印像素尺寸。
    #[cfg(test)]
    pub fn probe_paper(printer: &str, landscape: bool) -> Option<(i32, i32)> {
        let name_wide = to_wide(printer);
        let devmode = build_devmode(
            &name_wide,
            PrintOptions {
                landscape,
                color: None,
                duplex: None,
            },
        )?;
        let hdc = create_dc(&name_wide, &devmode);
        if hdc.0.is_null() {
            return None;
        }
        let width = unsafe { GetDeviceCaps(Some(hdc), HORZRES) };
        let height = unsafe { GetDeviceCaps(Some(hdc), VERTRES) };
        unsafe {
            let _ = DeleteDC(hdc);
        }
        Some((width, height))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 打印机驱动不是线程安全的，涉及真实打印机的测试需要串行执行。
    #[cfg(windows)]
    static PRINTER_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn fit_rect_centers_and_keeps_aspect() {
        let (x, y, width, height) = fit_rect(200, 100, 1000, 1000);
        assert_eq!((width, height), (1000, 500));
        assert_eq!((x, y), (0, 250));

        let (x, y, width, height) = fit_rect(100, 200, 300, 300);
        assert_eq!((width, height), (150, 300));
        assert_eq!((x, y), (75, 0));

        assert_eq!(fit_rect(0, 10, 100, 100), (0, 0, 0, 0));
    }

    #[test]
    #[cfg(windows)]
    fn draws_page_into_device_context_at_expected_position() {
        use windows::Win32::Graphics::Gdi::{
            CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, PatBlt, SelectObject,
            BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HGDIOBJ, WHITENESS,
        };

        let width = 400i32;
        let height = 300i32;
        let mut info = BITMAPINFO::default();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        };

        unsafe {
            let mem_dc = CreateCompatibleDC(None);
            assert!(!mem_dc.0.is_null(), "memory dc");
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let bitmap = CreateDIBSection(Some(mem_dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)
                .expect("dib section");
            assert!(!bits.is_null(), "dib bits");
            let previous = SelectObject(mem_dc, HGDIOBJ(bitmap.0));
            let _ = PatBlt(mem_dc, 0, 0, width, height, WHITENESS);

            // 200x100 的纯红图片在 400x300 画布中应缩放为 400x200 并垂直居中（y=50）。
            let page = image::RgbImage::from_pixel(200, 100, image::Rgb([255, 0, 0]));
            imp::draw_image_centered(mem_dc, &page, width, height).expect("draw");

            let pixel = |x: i32, y: i32| -> [u8; 3] {
                let offset = ((y * width + x) * 4) as usize;
                let data = std::slice::from_raw_parts(bits as *const u8, (width * height * 4) as usize);
                [data[offset + 2], data[offset + 1], data[offset]]
            };

            assert_eq!(pixel(200, 150), [255, 0, 0], "中心应被红色覆盖");
            assert_eq!(pixel(10, 150), [255, 0, 0], "缩放后图片宽度应铺满画布");
            assert_eq!(pixel(200, 20), [255, 255, 255], "顶部应保持画布底色");
            assert_eq!(pixel(200, 280), [255, 255, 255], "底部应保持画布底色");

            SelectObject(mem_dc, previous);
            let _ = DeleteObject(HGDIOBJ(bitmap.0));
            let _ = DeleteDC(mem_dc);
        }
    }

    #[test]
    #[cfg(windows)]
    fn draws_unpadded_row_width_without_shifting_pixels() {
        use windows::Win32::Graphics::Gdi::{
            CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, PatBlt, SelectObject,
            BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HGDIOBJ, WHITENESS,
        };

        // 595pt 页面在 300 DPI 下宽 2479 像素：一行 7437 字节，需要补齐到 7440。
        // 这里用 401 像素宽（1203 字节 → 1204）复现同样的行对齐问题。
        let width = 401i32;
        let height = 9i32;
        let mut info = BITMAPINFO::default();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        };

        unsafe {
            let mem_dc = CreateCompatibleDC(None);
            assert!(!mem_dc.0.is_null(), "memory dc");
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let bitmap = CreateDIBSection(Some(mem_dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)
                .expect("dib section");
            let previous = SelectObject(mem_dc, HGDIOBJ(bitmap.0));
            let _ = PatBlt(mem_dc, 0, 0, width, height, WHITENESS);

            // 左半红、右半蓝：行步长错误时最后一列会串到下一行，颜色随行漂移。
            let mut page = image::RgbImage::new(width as u32, height as u32);
            for y in 0..height as u32 {
                for x in 0..width as u32 {
                    let color = if x < 200 {
                        image::Rgb([255, 0, 0])
                    } else {
                        image::Rgb([0, 0, 255])
                    };
                    page.put_pixel(x, y, color);
                }
            }
            imp::draw_image_centered(mem_dc, &page, width, height).expect("draw");

            let pixel = |x: i32, y: i32| -> [u8; 3] {
                let offset = ((y * width + x) * 4) as usize;
                let data =
                    std::slice::from_raw_parts(bits as *const u8, (width * height * 4) as usize);
                [data[offset + 2], data[offset + 1], data[offset]]
            };

            for y in [0, height / 2, height - 1] {
                assert_eq!(pixel(0, y), [255, 0, 0], "第 {y} 行左端应为红色");
                assert_eq!(pixel(width - 1, y), [0, 0, 255], "第 {y} 行右端应为蓝色");
            }

            SelectObject(mem_dc, previous);
            let _ = DeleteObject(HGDIOBJ(bitmap.0));
            let _ = DeleteDC(mem_dc);
        }
    }

    #[test]
    #[cfg(windows)]
    fn devmode_attempts_prefer_requested_features_then_fall_back() {
        use windows::Win32::Graphics::Gdi::{DMORIENT_LANDSCAPE, DMORIENT_PORTRAIT, DMPAPER_A4};

        let attempts = imp::devmode_attempts(PrintOptions {
            landscape: true,
            color: Some(false),
            duplex: Some(true),
        });
        assert_eq!(
            attempts[0],
            imp::DevmodeAttempt {
                paper: Some(DMPAPER_A4 as i16),
                orientation: DMORIENT_LANDSCAPE as i16,
                color: Some(false),
                duplex: Some(true),
            }
        );
        assert!(
            attempts
                .iter()
                .any(|attempt| attempt.color == Some(false) && attempt.duplex.is_none()),
            "驱动不支持双面时应保留色彩设置",
        );
        assert!(
            attempts
                .iter()
                .any(|attempt| attempt.color.is_none() && attempt.duplex.is_none()),
            "应能退回只设置方向与纸张",
        );
        assert!(
            attempts.iter().any(|attempt| attempt.paper.is_none()),
            "A4 不可用时应退回驱动默认纸张",
        );

        let defaults = imp::devmode_attempts(PrintOptions::default());
        assert!(defaults
            .iter()
            .all(|attempt| attempt.color.is_none() && attempt.duplex.is_none()));
        assert!(defaults
            .iter()
            .all(|attempt| attempt.orientation == DMORIENT_PORTRAIT as i16));
        assert_eq!(defaults.len(), 2, "只有 A4 与默认纸张两种尝试");
    }

    #[test]
    #[cfg(windows)]
    fn apply_devmode_sets_color_and_duplex_fields() {
        use windows::Win32::Graphics::Gdi::{
            DEVMODEW, DMCOLOR_COLOR, DMCOLOR_MONOCHROME, DM_COLOR, DM_DUPLEX, DM_ORIENTATION,
            DM_PAPERSIZE, DMDUP_SIMPLEX, DMDUP_VERTICAL, DMORIENT_LANDSCAPE, DMPAPER_A4,
        };

        let mut devmode = DEVMODEW::default();
        imp::apply_devmode(
            &mut devmode,
            imp::DevmodeAttempt {
                paper: Some(DMPAPER_A4 as i16),
                orientation: DMORIENT_LANDSCAPE as i16,
                color: Some(false),
                duplex: Some(true),
            },
        );

        assert_eq!(
            devmode.dmFields.0,
            (DM_ORIENTATION | DM_PAPERSIZE | DM_COLOR | DM_DUPLEX).0
        );
        assert_eq!(devmode.dmColor, DMCOLOR_MONOCHROME);
        assert_eq!(devmode.dmDuplex, DMDUP_VERTICAL);
        assert_eq!(
            unsafe { devmode.Anonymous1.Anonymous1.dmPaperSize },
            DMPAPER_A4 as i16
        );

        let bytes = unsafe {
            std::slice::from_raw_parts(
                &devmode as *const DEVMODEW as *const u8,
                std::mem::size_of::<DEVMODEW>(),
            )
        };
        let applied = imp::read_applied_options(bytes);
        assert_eq!(applied.color, Some(false));
        assert_eq!(applied.duplex, Some(true));

        // ?????????
        let mut plain = DEVMODEW::default();
        imp::apply_devmode(
            &mut plain,
            imp::DevmodeAttempt {
                paper: None,
                orientation: DMORIENT_LANDSCAPE as i16,
                color: None,
                duplex: None,
            },
        );
        assert_eq!(plain.dmFields.0, DM_ORIENTATION.0);
        assert_eq!(plain.dmColor.0, 0, "未请求色彩时不应改动该字段");
        assert_eq!(plain.dmDuplex.0, 0, "未请求单双面时不应改动该字段");

        // ?? + ??
        let mut colored = DEVMODEW::default();
        imp::apply_devmode(
            &mut colored,
            imp::DevmodeAttempt {
                paper: None,
                orientation: DMORIENT_LANDSCAPE as i16,
                color: Some(true),
                duplex: Some(false),
            },
        );
        assert_eq!(colored.dmColor, DMCOLOR_COLOR);
        assert_eq!(colored.dmDuplex, DMDUP_SIMPLEX);
    }

    #[test]
    #[cfg(windows)]
    fn printer_dc_respects_requested_orientation() {
        let _guard = PRINTER_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());

        let (printers, default) = list_printers().expect("enumerate printers");
        let Some(printer) = default.or_else(|| printers.first().cloned()) else {
            return;
        };

        let Some((portrait_width, portrait_height)) = imp::probe_paper(&printer, false) else {
            return;
        };
        let Some((landscape_width, landscape_height)) = imp::probe_paper(&printer, true) else {
            return;
        };

        assert!(portrait_width > 0 && portrait_height > 0);
        assert!(landscape_width > 0 && landscape_height > 0);
        assert!(
            portrait_width <= portrait_height,
            "纵向应为竖版：{portrait_width}x{portrait_height}"
        );
        assert!(
            landscape_width > landscape_height,
            "横向应为横版：{landscape_width}x{landscape_height}"
        );
    }
}
