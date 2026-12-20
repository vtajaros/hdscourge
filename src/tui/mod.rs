pub mod ui;

use crate::collector::{collect_snapshot, sample_live_metrics, sysfs, trigger_self_test};
use crate::model::{DiskStatsSample, DriveReport, SelfTestKind, SystemSnapshot};
use crate::report::export_report;
use anyhow::Result;
use chrono::Local;
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use std::collections::HashMap;
use std::io;
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Overview,
    Smart,
    Info,
    LiveIo,
    SelfTests,
}

impl Tab {
    pub const ALL: [Tab; 5] = [
        Tab::Overview,
        Tab::Smart,
        Tab::Info,
        Tab::LiveIo,
        Tab::SelfTests,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Tab::Overview => "1 Overview",
            Tab::Smart => "2 S.M.A.R.T.",
            Tab::Info => "3 Info & Partitions",
            Tab::LiveIo => "4 Live Temp & I/O",
            Tab::SelfTests => "5 Self-Tests",
        }
    }

    pub fn index(self) -> usize {
        match self {
            Tab::Overview => 0,
            Tab::Smart => 1,
            Tab::Info => 2,
            Tab::LiveIo => 3,
            Tab::SelfTests => 4,
        }
    }

    pub fn next(self) -> Self {
        Self::ALL[(self.index() + 1) % Self::ALL.len()]
    }

    pub fn prev(self) -> Self {
        Self::ALL[(self.index() + Self::ALL.len() - 1) % Self::ALL.len()]
    }
}

#[derive(Debug, Clone)]
pub enum Modal {
    SelfTestPicker { selected: usize },
    ExportPicker { selected: usize },
    Notice { title: String, message: String },
}

pub struct App {
    pub snapshot: SystemSnapshot,
    pub selected_drive: usize,
    pub active_tab: Tab,
    pub smart_scroll: usize,
    pub modal: Option<Modal>,
    pub status_banner: Option<(String, Instant)>,
    pub device_filter: Option<String>,
    pub prev_diskstats: HashMap<String, DiskStatsSample>,
    pub last_live_tick: Instant,
    pub should_quit: bool,
}

impl App {
    pub fn new(snapshot: SystemSnapshot, device_filter: Option<String>) -> Self {
        Self {
            snapshot,
            selected_drive: 0,
            active_tab: Tab::Overview,
            smart_scroll: 0,
            modal: None,
            status_banner: None,
            device_filter,
            prev_diskstats: sysfs::read_diskstats(),
            last_live_tick: Instant::now(),
            should_quit: false,
        }
    }

    pub fn current_drive(&self) -> Option<&DriveReport> {
        self.snapshot.drives.get(self.selected_drive)
    }

    pub fn set_status(&mut self, msg: impl Into<String>) {
        self.status_banner = Some((msg.into(), Instant::now()));
    }

    pub fn refresh_full(&mut self) {
        match collect_snapshot(Some(&self.snapshot.drives), self.device_filter.as_deref()) {
            Ok(new_snap) => {
                self.snapshot = new_snap;
                if self.selected_drive >= self.snapshot.drives.len() {
                    self.selected_drive = self.snapshot.drives.len().saturating_sub(1);
                }
                self.set_status("Refreshed S.M.A.R.T. & disk data.");
            }
            Err(err) => {
                self.set_status(format!("Refresh failed: {err}"));
            }
        }
    }

    pub fn tick_live(&mut self) {
        let now = Instant::now();
        let elapsed = now.duration_since(self.last_live_tick).as_secs_f64();
        if elapsed >= 0.9 {
            sample_live_metrics(
                &mut self.snapshot.drives,
                &mut self.prev_diskstats,
                elapsed,
            );
            self.last_live_tick = now;
        }
        if let Some((_, ts)) = &self.status_banner {
            if ts.elapsed() > Duration::from_secs(6) {
                self.status_banner = None;
            }
        }
    }

    pub fn handle_key(&mut self, code: KeyCode, modifiers: KeyModifiers) {
        if modifiers.contains(KeyModifiers::CONTROL) && code == KeyCode::Char('c') {
            self.should_quit = true;
            return;
        }

        if let Some(modal) = self.modal.clone() {
            self.handle_modal_key(modal, code);
            return;
        }

        match code {
            KeyCode::Char('q') | KeyCode::Esc => self.should_quit = true,
            KeyCode::Up => {
                if self.selected_drive > 0 {
                    self.selected_drive -= 1;
                    self.smart_scroll = 0;
                }
            }
            KeyCode::Down => {
                if self.selected_drive + 1 < self.snapshot.drives.len() {
                    self.selected_drive += 1;
                    self.smart_scroll = 0;
                }
            }
            KeyCode::Tab | KeyCode::Right | KeyCode::Char('l') => {
                self.active_tab = self.active_tab.next();
                self.smart_scroll = 0;
            }
            KeyCode::BackTab | KeyCode::Left | KeyCode::Char('h') => {
                self.active_tab = self.active_tab.prev();
                self.smart_scroll = 0;
            }
            KeyCode::Char('1') => {
                self.active_tab = Tab::Overview;
                self.smart_scroll = 0;
            }
            KeyCode::Char('2') => {
                self.active_tab = Tab::Smart;
                self.smart_scroll = 0;
            }
            KeyCode::Char('3') => {
                self.active_tab = Tab::Info;
                self.smart_scroll = 0;
            }
            KeyCode::Char('4') => {
                self.active_tab = Tab::LiveIo;
                self.smart_scroll = 0;
            }
            KeyCode::Char('5') => {
                self.active_tab = Tab::SelfTests;
                self.smart_scroll = 0;
            }
            KeyCode::Char('j') | KeyCode::PageDown => {
                let max_rows = self
                    .current_drive()
                    .map(|d| d.attributes.len().saturating_sub(1))
                    .unwrap_or(0);
                if self.smart_scroll < max_rows {
                    self.smart_scroll += 1;
                }
            }
            KeyCode::Char('k') | KeyCode::PageUp => {
                self.smart_scroll = self.smart_scroll.saturating_sub(1);
            }
            KeyCode::Char('r') => {
                self.refresh_full();
            }
            KeyCode::Char('t') => {
                if self.current_drive().is_some() {
                    self.modal = Some(Modal::SelfTestPicker { selected: 0 });
                }
            }
            KeyCode::Char('e') => {
                self.modal = Some(Modal::ExportPicker { selected: 0 });
            }
            _ => {}
        }
    }

    fn handle_modal_key(&mut self, modal: Modal, code: KeyCode) {
        match modal {
            Modal::Notice { .. } => {
                if matches!(
                    code,
                    KeyCode::Enter | KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char(' ')
                ) {
                    self.modal = None;
                }
            }
            Modal::SelfTestPicker { selected } => match code {
                KeyCode::Esc | KeyCode::Char('q') => self.modal = None,
                KeyCode::Up | KeyCode::Char('k') => {
                    self.modal = Some(Modal::SelfTestPicker {
                        selected: selected.saturating_sub(1),
                    });
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    self.modal = Some(Modal::SelfTestPicker {
                        selected: (selected + 1).min(1),
                    });
                }
                KeyCode::Enter => {
                    let kind = if selected == 0 {
                        SelfTestKind::Short
                    } else {
                        SelfTestKind::Long
                    };
                    if let Some(drive) = self.current_drive() {
                        let dev = drive.device_path.clone();
                        let mode = self.snapshot.privilege_mode;
                        match trigger_self_test(mode, &dev, kind) {
                            Ok(msg) => {
                                self.modal = Some(Modal::Notice {
                                    title: format!("Self-Test Started ({dev})"),
                                    message: msg,
                                });
                            }
                            Err(err) => {
                                self.modal = Some(Modal::Notice {
                                    title: "Self-Test Failed".to_string(),
                                    message: err.to_string(),
                                });
                            }
                        }
                    } else {
                        self.modal = None;
                    }
                }
                _ => {}
            },
            Modal::ExportPicker { selected } => match code {
                KeyCode::Esc | KeyCode::Char('q') => self.modal = None,
                KeyCode::Up | KeyCode::Char('k') => {
                    self.modal = Some(Modal::ExportPicker {
                        selected: selected.saturating_sub(1),
                    });
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    self.modal = Some(Modal::ExportPicker {
                        selected: (selected + 1).min(1),
                    });
                }
                KeyCode::Enter => {
                    let ts = Local::now().format("%Y%m%d-%H%M%S");
                    let ext = if selected == 0 { "txt" } else { "json" };
                    let filename = format!("hdscourge-report-{ts}.{ext}");
                    let path = PathBuf::from(&filename);
                    match export_report(&self.snapshot, &path) {
                        Ok(()) => {
                            self.modal = Some(Modal::Notice {
                                title: "Report Exported".to_string(),
                                message: format!("Saved full disk health report to:\n{}", path.display()),
                            });
                        }
                        Err(err) => {
                            self.modal = Some(Modal::Notice {
                                title: "Export Failed".to_string(),
                                message: err.to_string(),
                            });
                        }
                    }
                }
                _ => {}
            },
        }
    }
}

pub fn run_tui(snapshot: SystemSnapshot, device_filter: Option<String>, refresh_secs: u64) -> Result<()> {
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let mut app = App::new(snapshot, device_filter);
    let mut last_full_refresh = Instant::now();
    let full_refresh_interval = Duration::from_secs(refresh_secs.max(5));

    let res = (|| -> Result<()> {
        loop {
            terminal.draw(|f| ui::draw(f, &app))?;

            if event::poll(Duration::from_millis(250))? {
                if let Event::Key(key) = event::read()? {
                    if key.kind == KeyEventKind::Press {
                        app.handle_key(key.code, key.modifiers);
                    }
                }
            }

            if app.should_quit {
                break;
            }

            app.tick_live();
            if last_full_refresh.elapsed() >= full_refresh_interval {
                app.refresh_full();
                last_full_refresh = Instant::now();
            }
        }
        Ok(())
    })();

    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    terminal.show_cursor()?;

    res
}
