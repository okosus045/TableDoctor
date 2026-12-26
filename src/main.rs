use clap::{Args, Parser, Subcommand};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
use tabledoctor::*;
#[derive(Parser)]
#[command(
    version,
    about = "Local CSV/TSV quality audit and normalized new-file export"
)]
struct Cli {
    #[command(subcommand)]
    operation: Option<Operation>,
    #[arg(long)]
    gui: bool,
}
#[derive(Subcommand)]
enum Operation {
    Audit {
        #[command(flatten)]
        input: Input,
        #[arg(long)]
        json: bool,
        #[arg(long)]
        preview_values: bool,
    },
    Export {
        #[command(flatten)]
        input: Input,
        #[arg(long)]
        output: PathBuf,
        #[arg(long, default_value = "comma")]
        out_delimiter: String,
        #[arg(long, default_value = "utf-8-sig")]
        out_encoding: String,
        #[arg(long, default_value = "escape")]
        formula: String,
        #[arg(long, default_value = "reject")]
        ragged: String,
    },
}
#[derive(Args)]
struct Input {
    #[arg(long)]
    file: PathBuf,
    #[arg(long, default_value = "auto")]
    encoding: String,
    #[arg(long, default_value = "auto")]
    delimiter: String,
    #[arg(long)]
    no_header: bool,
    #[arg(long, default_value_t = 200_000)]
    max_rows: usize,
    #[arg(long, default_value_t = 128)]
    max_mib: u64,
}
impl Input {
    fn options(&self) -> Options {
        Options {
            encoding: self.encoding.clone(),
            delimiter: self.delimiter.clone(),
            header: !self.no_header,
            max_rows: self.max_rows,
            max_mib: self.max_mib,
        }
    }
}
fn run(a: Cli, c: &AtomicBool) -> Result<i32> {
    if a.gui || a.operation.is_none() {
        #[cfg(feature = "gui")]
        {
            ui::run()?;
            return Ok(0);
        }
        #[cfg(not(feature = "gui"))]
        {
            return Err("GUI feature not built".into());
        }
    }
    match a.operation.unwrap() {
        Operation::Audit {
            input,
            json,
            preview_values: reveal,
        } => {
            let a = audit(&input.file, &input.options(), Some(c))?;
            let mut r = a.report.clone();
            if reveal {
                eprintln!("Warning: explicitly requested private row values in output.");
                r["explicit_preview"] =
                    serde_json::json!(preview_values(&input.file, &a, Some(c))?);
            }
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&r).map_err(|e| e.to_string())?
                );
            } else {
                println!(
                    "Encoding: {} | Delimiter: {}",
                    r["format"]["encoding"], r["format"]["delimiter"]
                );
                println!(
                    "{} records, {} columns, {} ragged, {} duplicate occurrence(s)",
                    r["records"],
                    r["expected_columns"],
                    r["ragged_records"],
                    r["duplicate_occurrences"]
                );
                println!(
                    "Empty columns: {}; mixed type families: {}; formula-like cells: {}",
                    r["empty_columns"], r["mixed_type_columns"], r["formula_risk_cells"]
                );
                for note in r["format"]["notes"].as_array().into_iter().flatten() {
                    println!("Format note: {}", note.as_str().unwrap_or(""));
                }
                for e in r["errors"].as_array().into_iter().flatten() {
                    println!("Error: {}", e["message"].as_str().unwrap_or(""));
                }
                if reveal {
                    println!("{}", r["explicit_preview"]);
                }
            }
            Ok(
                if r["complete"] == true && r["ragged_records"].as_u64() == Some(0) {
                    0
                } else {
                    1
                },
            )
        }
        Operation::Export {
            input,
            output,
            out_delimiter,
            out_encoding,
            formula,
            ragged,
        } => {
            let p = ExportOptions {
                delimiter: out_delimiter,
                encoding: out_encoding,
                formula,
                ragged,
            };
            if p.formula == "preserve" {
                eprintln!("Warning: formula-like values will be preserved.");
            }
            let r = safe_export(&input.file, &output, &input.options(), &p, None, Some(c))?;
            println!(
                "{}",
                serde_json::to_string_pretty(&r).map_err(|e| e.to_string())?
            );
            Ok(0)
        }
    }
}
fn main() {
    let a = Cli::parse();
    let cancel = Arc::new(AtomicBool::new(false));
    let handler = cancel.clone();
    let _ = ctrlc::set_handler(move || handler.store(true, Ordering::Relaxed));
    match run(a, &cancel) {
        Ok(code) => std::process::exit(code),
        Err(e) => {
            eprintln!("TableDoctor: {e}");
            std::process::exit(if cancel.load(Ordering::Relaxed) {
                130
            } else {
                2
            })
        }
    }
}
#[cfg(feature = "gui")]
mod ui {
    use super::*;
    use eframe::egui;
    use std::{sync::mpsc, thread};
    enum Done {
        Audit(Result<Audit>),
        Sample(Result<Vec<Vec<String>>>),
        Export(Result<serde_json::Value>),
    }
    struct App {
        path: Option<PathBuf>,
        o: Options,
        p: ExportOptions,
        audit: Option<Audit>,
        private: Option<Vec<Vec<String>>>,
        tab: usize,
        status: String,
        work: Option<mpsc::Receiver<Done>>,
        cancel: Option<Arc<AtomicBool>>,
    }
    impl Default for App {
        fn default() -> Self {
            Self {
                path: None,
                o: Options::default(),
                p: ExportOptions::default(),
                audit: None,
                private: None,
                tab: 0,
                status: "Choose a local CSV/TSV.".into(),
                work: None,
                cancel: None,
            }
        }
    }
    impl App {
        fn clear(&mut self) {
            self.audit = None;
            self.private = None;
        }
        fn worker(&mut self) -> (mpsc::Sender<Done>, Arc<AtomicBool>) {
            let (tx, rx) = mpsc::channel();
            let c = Arc::new(AtomicBool::new(false));
            self.cancel = Some(c.clone());
            self.work = Some(rx);
            (tx, c)
        }
    }
    impl eframe::App for App {
        fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
            if let Some(done) = self.work.as_ref().and_then(|r| r.try_recv().ok()) {
                self.work = None;
                self.cancel = None;
                match done {
                    Done::Audit(Ok(a)) => {
                        self.audit = Some(a);
                        self.status = "Quality audit complete. Review evidence.".into();
                    }
                    Done::Sample(Ok(s)) => {
                        self.private = Some(s);
                        self.status = "Private sample revealed locally.".into();
                    }
                    Done::Export(Ok(_)) => {
                        self.status = "Verified new normalized copy created.".into()
                    }
                    Done::Audit(Err(e)) | Done::Sample(Err(e)) | Done::Export(Err(e)) => {
                        self.status = e
                    }
                }
            }
            if self.work.is_some() {
                ctx.request_repaint_after(std::time::Duration::from_millis(80));
            }
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.heading("TableDoctor");
                ui.label(
                    "Local quality evidence • No private values in reports • Read-only originals",
                );
                ui.separator();
                ui.add_enabled_ui(self.work.is_none(), |ui| {
                    let mut changed = false;
                    ui.horizontal(|ui| {
                        if ui.button("Choose table…").clicked() {
                            if let Some(p) = rfd::FileDialog::new().pick_file() {
                                self.path = Some(p);
                                changed = true;
                            }
                        }
                        if let Some(p) = &self.path {
                            ui.label(p.file_name().unwrap_or_default().to_string_lossy());
                        }
                        egui::ComboBox::from_label("Delimiter")
                            .selected_text(&self.o.delimiter)
                            .show_ui(ui, |ui| {
                                for n in
                                    std::iter::once("auto").chain(DELIMITERS.iter().map(|x| x.0))
                                {
                                    changed |= ui
                                        .selectable_value(&mut self.o.delimiter, n.into(), n)
                                        .changed();
                                }
                            });
                        egui::ComboBox::from_label("Encoding")
                            .selected_text(&self.o.encoding)
                            .show_ui(ui, |ui| {
                                for n in ENCODINGS {
                                    changed |= ui
                                        .selectable_value(&mut self.o.encoding, n.into(), n)
                                        .changed();
                                }
                            });
                    });
                    ui.horizontal(|ui| {
                        changed |= ui
                            .checkbox(&mut self.o.header, "First row is header")
                            .changed();
                        ui.label("Max rows");
                        changed |= ui
                            .add(egui::DragValue::new(&mut self.o.max_rows).range(1..=1_000_000))
                            .changed();
                        ui.label("Max MiB");
                        changed |= ui
                            .add(egui::DragValue::new(&mut self.o.max_mib).range(1..=128))
                            .changed();
                    });
                    if changed {
                        self.clear();
                    }
                    ui.horizontal(|ui| {
                        if ui.button("Audit table").clicked() {
                            self.clear();
                            if let Some(p) = self.path.clone() {
                                let o = self.o.clone();
                                let (tx, c) = self.worker();
                                self.status = "Auditing locally…".into();
                                thread::spawn(move || {
                                    let _ = tx.send(Done::Audit(audit(&p, &o, Some(&c))));
                                });
                            }
                        }
                        if ui.button("Save aggregate JSON…").clicked() {
                            if let Some(a) = &self.audit {
                                if let Some(p) = rfd::FileDialog::new()
                                    .set_file_name("audit.json")
                                    .save_file()
                                {
                                    self.status = save_report(&p, &a.report)
                                        .map(|_| "New report saved.".into())
                                        .unwrap_or_else(|e| e);
                                }
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        egui::ComboBox::from_label("Output delimiter")
                            .selected_text(&self.p.delimiter)
                            .show_ui(ui, |ui| {
                                for (n, _) in DELIMITERS {
                                    ui.selectable_value(&mut self.p.delimiter, n.into(), n);
                                }
                            });
                        egui::ComboBox::from_label("Output encoding")
                            .selected_text(&self.p.encoding)
                            .show_ui(ui, |ui| {
                                for n in ["utf-8-sig", "utf-8"] {
                                    ui.selectable_value(&mut self.p.encoding, n.into(), n);
                                }
                            });
                        egui::ComboBox::from_label("Formula")
                            .selected_text(&self.p.formula)
                            .show_ui(ui, |ui| {
                                for n in ["escape", "preserve"] {
                                    ui.selectable_value(&mut self.p.formula, n.into(), n);
                                }
                            });
                        egui::ComboBox::from_label("Ragged")
                            .selected_text(&self.p.ragged)
                            .show_ui(ui, |ui| {
                                for n in ["reject", "preserve", "pad-short"] {
                                    ui.selectable_value(&mut self.p.ragged, n.into(), n);
                                }
                            });
                    });
                    if ui.button("Export normalized copy…").clicked() {
                        if let (Some(path), Some(a), Some(dest)) = (
                            self.path.clone(),
                            self.audit.clone(),
                            rfd::FileDialog::new()
                                .set_file_name("normalized.csv")
                                .save_file(),
                        ) {
                            let o = self.o.clone();
                            let p = self.p.clone();
                            let (tx, c) = self.worker();
                            self.status = "Re-auditing, staging and verifying…".into();
                            thread::spawn(move || {
                                let _ = tx.send(Done::Export(safe_export(
                                    &path,
                                    &dest,
                                    &o,
                                    &p,
                                    Some(&a),
                                    Some(&c),
                                )));
                            });
                        }
                    }
                    ui.separator();
                    ui.horizontal(|ui| {
                        for (i, name) in [
                            "Overview",
                            "Column evidence",
                            "Row-length issues",
                            "Private sample",
                        ]
                        .iter()
                        .enumerate()
                        {
                            ui.selectable_value(&mut self.tab, i, *name);
                        }
                    });
                    if self.tab == 3 {
                        ui.label("Private values never included in saved aggregate report.");
                        if ui
                            .button("Explicitly reveal up to 8 rows locally")
                            .clicked()
                        {
                            self.private = None;
                            if let (Some(p), Some(a)) = (self.path.clone(), self.audit.clone()) {
                                let (tx, c) = self.worker();
                                thread::spawn(move || {
                                    let _ = tx.send(Done::Sample(preview_values(&p, &a, Some(&c))));
                                });
                            }
                        }
                        if ui.button("Hide private sample").clicked() {
                            self.private = None;
                        }
                    }
                });
                if self.work.is_some() && ui.button("Cancel").clicked() {
                    if let Some(c) = &self.cancel {
                        c.store(true, Ordering::Relaxed);
                    }
                }
                egui::ScrollArea::vertical()
                    .max_height((ui.available_height() - 32.).max(60.))
                    .show(ui, |ui| {
                        if let Some(a) = &self.audit {
                            if self.tab == 3 {
                                if let Some(rows) = &self.private {
                                    ui.monospace(
                                        serde_json::to_string_pretty(rows).unwrap_or_default(),
                                    );
                                }
                            } else {
                                let v = if self.tab == 1 {
                                    &a.report["columns"]
                                } else if self.tab == 2 {
                                    &a.report["row_length_issues"]
                                } else {
                                    &a.report
                                };
                                ui.monospace(serde_json::to_string_pretty(v).unwrap_or_default());
                            }
                        }
                    });
                ui.label(&self.status);
            });
        }
    }
    pub fn run() -> Result<()> {
        eframe::run_native(
            "TableDoctor",
            eframe::NativeOptions {
                viewport: egui::ViewportBuilder::default().with_inner_size([1000., 740.]),
                ..Default::default()
            },
            Box::new(|cc| {
                cc.egui_ctx.set_visuals(egui::Visuals::dark());
                Ok(Box::<App>::default())
            }),
        )
        .map_err(|e| e.to_string())
    }
}
