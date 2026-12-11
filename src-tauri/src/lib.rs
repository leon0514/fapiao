//! 发票管家后端入口。

mod classify;
mod content;
mod db;
mod error;
mod import;
mod models;
mod nativeprint;
mod parser;
mod pdf;
mod state;
mod text;
mod trips;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use tauri::Manager;

use crate::state::AppState;

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            let invoices_dir = data_dir.join("invoices");
            let previews_dir = data_dir.join("previews");
            std::fs::create_dir_all(&invoices_dir)?;
            std::fs::create_dir_all(&previews_dir)?;

            let conn = db::open(&data_dir.join("fapiao.db"))?;
            let pdfium_path = locate_pdfium(app.handle());

            let db = Arc::new(Mutex::new(conn));
            let pdfium = Arc::new(Mutex::new(None));

            app.manage(AppState {
                db: db.clone(),
                pdfium: pdfium.clone(),
                pdfium_path: pdfium_path.clone(),
                invoices_dir,
                previews_dir,
            });

            // 旧版本导入的单据没有行程明细，后台静默补齐。
            let backfill_db = db.clone();
            let backfill_pdfium = pdfium.clone();
            std::thread::spawn(move || {
                state::backfill_trips(&backfill_db, &backfill_pdfium, &pdfium_path);
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            state::get_engine_status,
            state::pick_pdfs,
            state::import_pdfs,
            state::export_all_jpgs,
            state::list_printers,
            state::print_plan,
            state::print_documents,
            state::list_invoices,
            state::get_stats,
            state::get_invoice,
            state::update_invoice,
            state::refresh_invoice_trips,
            state::set_invoice_status,
            state::delete_invoice,
            state::get_preview,
            state::regenerate_previews,
            state::open_invoice_file,
            state::reveal_invoice_file,
        ])
        .run(tauri::generate_context!())
        .expect("运行发票管家失败");
}

fn locate_pdfium(app: &tauri::AppHandle) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();

    if let Ok(path) = std::env::var("FAPIAO_PDFIUM_PATH") {
        candidates.push(PathBuf::from(path));
    }
    if let Ok(resource_dir) = app.path().resource_dir() {
        candidates.push(resource_dir.join("pdfium.dll"));
        candidates.push(resource_dir.join("pdfium").join("pdfium.dll"));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            candidates.push(parent.join("pdfium.dll"));
            candidates.push(parent.join("resources").join("pdfium.dll"));
        }
    }
    candidates.push(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("pdfium")
            .join("bin")
            .join("pdfium.dll"),
    );

    candidates.into_iter().find(|path| path.is_file())
}
