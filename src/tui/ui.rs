use crate::model::{
    AttributeStatus, DriveReport, HealthGrade, SelfTestKind, format_bytes, format_bytes_decimal,
    format_power_on_hours, format_remaining_days,
};
use crate::tui::{App, Modal, Tab};
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, Borders, Cell, Clear, Gauge, List, ListItem, Paragraph, Row, Sparkline, Table, Tabs,
    Wrap,
};

const ACCENT: Color = Color::Cyan;
const MUTED: Color = Color::Rgb(160, 170, 185); // readable on dark/wallpaper backgrounds
const BAR_EMPTY: Color = Color::Rgb(60, 66, 78);
// Fixed 24-bit Truecolor semantic status colors (immune to wallpaper-synced ANSI palettes)
const OK_COLOR: Color = Color::Rgb(63, 185, 80);    // Green  (#3fb950)
const WARN_COLOR: Color = Color::Rgb(240, 136, 62); // Orange (#f0883e)
const CRIT_COLOR: Color = Color::Rgb(248, 81, 73);  // Red    (#f85149)

pub fn draw(f: &mut Frame, app: &App) {
    let root = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3), // Header
            Constraint::Min(10),   // Body
            Constraint::Length(2), // Footer
        ])
        .split(f.area());

    draw_header(f, root[0], app);

    let body = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Length(32), Constraint::Min(40)])
        .split(root[1]);

    draw_sidebar(f, body[0], app);
    draw_main_pane(f, body[1], app);
    draw_footer(f, root[2], app);

    if let Some(modal) = &app.modal {
        draw_modal(f, modal);
    }
}

fn draw_header(f: &mut Frame, area: Rect, app: &App) {
    let priv_color = if app.snapshot.privilege_mode.has_smart() {
        OK_COLOR
    } else {
        WARN_COLOR
    };

    let line = Line::from(vec![
        Span::styled(
            " HDSCOURGE ",
            Style::default()
                .fg(Color::Black)
                .bg(ACCENT)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw("  Native Linux Disk Health Monitor   "),
        Span::styled(
            format!("[{}]", app.snapshot.privilege_mode.label()),
            Style::default().fg(priv_color).add_modifier(Modifier::BOLD),
        ),
        Span::raw("   "),
        Span::styled(
            format!(
                "Drives: {}  |  Updated: {}",
                app.snapshot.drives.len(),
                app.snapshot.collected_at.format("%H:%M:%S")
            ),
            Style::default().fg(MUTED),
        ),
    ]);

    let header = Paragraph::new(line).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(MUTED)),
    );
    f.render_widget(header, area);
}

fn draw_sidebar(f: &mut Frame, area: Rect, app: &App) {
    let items: Vec<ListItem> = app
        .snapshot
        .drives
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let selected = i == app.selected_drive;
            let health_str = d
                .health
                .health_pct
                .map(|p| format!("{p:>3}%"))
                .unwrap_or_else(|| " N/A".to_string());
            let temp_str = d
                .temperature
                .current_c
                .map(|t| format!("{t:>2.0}°C"))
                .unwrap_or_else(|| "--°C".to_string());

            let h_color = grade_color(d.health.grade);
            let t_color = temp_color(d);

            let prefix = if selected { "▶ " } else { "  " };
            let line1 = Line::from(vec![
                Span::styled(
                    prefix,
                    Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("{:<10}", d.kname),
                    Style::default()
                        .fg(if selected { Color::White } else { Color::Gray })
                        .add_modifier(if selected {
                            Modifier::BOLD
                        } else {
                            Modifier::empty()
                        }),
                ),
                Span::raw(" "),
                Span::styled(
                    health_str,
                    Style::default().fg(h_color).add_modifier(Modifier::BOLD),
                ),
                Span::raw(" "),
                Span::styled(temp_str, Style::default().fg(t_color)),
            ]);

            let model_trunc = truncate(&d.model, 26);
            let line2 = Line::from(vec![
                Span::raw("   "),
                Span::styled(model_trunc, Style::default().fg(MUTED)),
            ]);

            let style = if selected {
                Style::default().bg(Color::Rgb(30, 38, 48))
            } else {
                Style::default()
            };

            let used: u64 = d.partitions.iter().filter_map(|p| p.fs_used_bytes).sum();
            let line3 = if d.size_bytes > 0 && d.partitions.iter().any(|p| p.fs_used_bytes.is_some()) {
                let pct = used as f64 / d.size_bytes as f64 * 100.0;
                let mut spans = vec![Span::raw("   ")];
                spans.extend(usage_bar(pct, 14));
                spans.push(Span::styled(format!(" {pct:.0}% used"), Style::default().fg(MUTED)));
                Line::from(spans)
            } else {
                Line::from(vec![Span::raw("   "), Span::styled("no mounted filesystems", Style::default().fg(MUTED))])
            };

            ListItem::new(vec![line1, line2, line3, Line::from("")]).style(style)
        })
        .collect();

    let list = List::new(items).block(
        Block::default()
            .title(" Physical Drives ")
            .borders(Borders::ALL)
            .border_style(Style::default().fg(ACCENT)),
    );
    f.render_widget(list, area);
}

fn draw_main_pane(f: &mut Frame, area: Rect, app: &App) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(6)])
        .split(area);

    let tab_titles: Vec<Line> = Tab::ALL
        .iter()
        .map(|t| Line::from(format!(" {} ", t.title())))
        .collect();

    let tabs = Tabs::new(tab_titles)
        .select(app.active_tab.index())
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(MUTED)),
        )
        .highlight_style(
            Style::default()
                .fg(Color::Black)
                .bg(ACCENT)
                .add_modifier(Modifier::BOLD),
        );
    f.render_widget(tabs, chunks[0]);

    let Some(drive) = app.current_drive() else {
        let empty = Paragraph::new("No physical storage drives detected on this system.")
            .alignment(Alignment::Center)
            .block(Block::default().borders(Borders::ALL));
        f.render_widget(empty, chunks[1]);
        return;
    };

    match app.active_tab {
        Tab::Overview => draw_overview_tab(f, chunks[1], drive),
        Tab::Smart => draw_smart_tab(f, chunks[1], drive, app.smart_scroll),
        Tab::Info => draw_info_tab(f, chunks[1], drive),
        Tab::LiveIo => draw_live_io_tab(f, chunks[1], drive),
        Tab::SelfTests => draw_self_tests_tab(f, chunks[1], drive),
    }
}

fn draw_overview_tab(f: &mut Frame, area: Rect, drive: &DriveReport) {
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(5), // Health & Performance gauges
            Constraint::Length(8), // Key telemetry cards
            Constraint::Min(6),    // Plain-English diagnostic summary
        ])
        .split(area);

    // Gauges row
    let gauge_cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(rows[0]);

    let health_pct = drive.health.health_pct.unwrap_or(0);
    let health_label = drive
        .health
        .health_pct
        .map(|p| format!("{p}% — {}", drive.health.grade.label()))
        .unwrap_or_else(|| "N/A (needs SMART access)".to_string());
    let health_gauge = Gauge::default()
        .block(
            Block::default()
                .title(" Health ")
                .borders(Borders::ALL)
                .border_style(Style::default().fg(grade_color(drive.health.grade))),
        )
        .gauge_style(
            Style::default()
                .fg(grade_color(drive.health.grade))
                .bg(Color::Rgb(30, 30, 36)),
        )
        .percent(health_pct as u16)
        .label(health_label);
    f.render_widget(health_gauge, gauge_cols[0]);

    let perf_pct = drive.health.performance_pct.unwrap_or(0);
    let perf_label = drive
        .health
        .performance_pct
        .map(|p| format!("{p}%"))
        .unwrap_or_else(|| "N/A".to_string());
    let perf_color = if drive.health.performance_pct.is_none() {
        MUTED
    } else if perf_pct >= 90 {
        OK_COLOR
    } else if perf_pct >= 70 {
        WARN_COLOR
    } else {
        CRIT_COLOR
    };
    let perf_gauge = Gauge::default()
        .block(
            Block::default()
                .title(" Performance ")
                .borders(Borders::ALL)
                .border_style(Style::default().fg(perf_color)),
        )
        .gauge_style(Style::default().fg(perf_color).bg(Color::Rgb(30, 30, 36)))
        .percent(perf_pct as u16)
        .label(perf_label);
    f.render_widget(perf_gauge, gauge_cols[1]);

    // Telemetry grid
    let stat_cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(rows[1]);

    let temp_str = drive
        .temperature
        .current_c
        .map(|t| format!("{t:.1} °C"))
        .unwrap_or_else(|| "N/A".to_string());
    let temp_limits = match (drive.temperature.warning_c, drive.temperature.critical_c) {
        (Some(w), Some(c)) => format!("warn {w:.0}°C / crit {c:.0}°C"),
        (Some(w), None) => format!("warn {w:.0}°C"),
        _ => "standard limits".to_string(),
    };
    let poh_str = drive
        .power_on_hours
        .map(format_power_on_hours)
        .unwrap_or_else(|| "N/A".to_string());
    let rem_str = drive
        .health
        .estimated_remaining_days
        .map(format_remaining_days)
        .unwrap_or_else(|| "N/A".to_string());

    let left_lines = vec![
        kv_line("Device", &format!("{} ({})", drive.device_path, drive.kind.label()), Color::White),
        kv_line("Temperature", &format!("{temp_str}  ({temp_limits})"), temp_color(drive)),
        kv_line("Power-On Time", &poh_str, Color::White),
        kv_line("Est. Lifetime", &rem_str, grade_color(drive.health.grade)),
        kv_line(
            "Power Cycles",
            &drive
                .power_cycles
                .map(|c| c.to_string())
                .unwrap_or_else(|| "N/A".to_string()),
            Color::White,
        ),
    ];
    let left_card = Paragraph::new(left_lines).block(
        Block::default()
            .title(" Vital Signs ")
            .borders(Borders::ALL)
            .border_style(Style::default().fg(MUTED)),
    );
    f.render_widget(left_card, stat_cols[0]);

    let tbw_str = drive
        .total_written_bytes
        .map(format_bytes_decimal)
        .unwrap_or_else(|| "N/A".to_string());
    let tbr_str = drive
        .total_read_bytes
        .map(format_bytes_decimal)
        .unwrap_or_else(|| "N/A".to_string());
    let smart_str = match drive.health.smart_passed {
        Some(true) => "PASSED",
        Some(false) => "FAILED",
        None => "Unavailable",
    };
    let smart_col = match drive.health.smart_passed {
        Some(true) => OK_COLOR,
        Some(false) => CRIT_COLOR,
        None => WARN_COLOR,
    };

    let right_lines = vec![
        kv_line("Model", &drive.model, Color::White),
        kv_line(
            "Capacity",
            &format!(
                "{} ({})",
                format_bytes(drive.size_bytes),
                format_bytes_decimal(drive.size_bytes)
            ),
            Color::White,
        ),
        kv_line("S.M.A.R.T. Status", smart_str, smart_col),
        kv_line("Total Written", &tbw_str, Color::White),
        kv_line("Total Read", &tbr_str, Color::White),
    ];
    let right_card = Paragraph::new(right_lines).block(
        Block::default()
            .title(" Endurance & Capacity ")
            .borders(Borders::ALL)
            .border_style(Style::default().fg(MUTED)),
    );
    f.render_widget(right_card, stat_cols[1]);

    // Diagnostic summary box
    let summary_lines: Vec<Line> = drive
        .health
        .summary_lines
        .iter()
        .map(|l| {
            let style = if l.starts_with("CRITICAL") {
                Style::default().fg(CRIT_COLOR).add_modifier(Modifier::BOLD)
            } else if l.starts_with('•') {
                Style::default().fg(WARN_COLOR)
            } else {
                Style::default().fg(Color::White)
            };
            Line::from(Span::styled(l.clone(), style))
        })
        .collect();

    let summary = Paragraph::new(summary_lines)
        .wrap(Wrap { trim: true })
        .block(
            Block::default()
                .title(" Diagnostic Summary ")
                .borders(Borders::ALL)
                .border_style(Style::default().fg(MUTED)),
        );
    f.render_widget(summary, rows[2]);
}

fn draw_smart_tab(f: &mut Frame, area: Rect, drive: &DriveReport, scroll: usize) {
    if drive.attributes.is_empty() {
        let msg = if drive.smart_available {
            "No S.M.A.R.T. attributes were reported by this drive."
        } else {
            "S.M.A.R.T. attributes require elevated privileges.\nRun `sudo hdscourge` or configure passwordless smartctl with `hdscourge --print-sudoers`."
        };
        let p = Paragraph::new(msg)
            .alignment(Alignment::Center)
            .wrap(Wrap { trim: true })
            .block(
                Block::default()
                    .title(" S.M.A.R.T. Attributes ")
                    .borders(Borders::ALL),
            );
        f.render_widget(p, area);
        return;
    }

    let header = Row::new(vec![
        Cell::from("ID"),
        Cell::from("Attribute"),
        Cell::from("Val"),
        Cell::from("Worst"),
        Cell::from("Thresh"),
        Cell::from("Raw Value"),
        Cell::from("Status"),
    ])
    .style(Style::default().fg(ACCENT).add_modifier(Modifier::BOLD));

    let rows: Vec<Row> = drive
        .attributes
        .iter()
        .skip(scroll)
        .map(|a| {
            let (st_label, st_color) = match a.status {
                AttributeStatus::Ok => ("OK", OK_COLOR),
                AttributeStatus::Warning => ("WARN", WARN_COLOR),
                AttributeStatus::Critical => ("CRIT", CRIT_COLOR),
            };
            Row::new(vec![
                Cell::from(a.id.clone()),
                Cell::from(a.name.clone()),
                Cell::from(a.value.map(|v| v.to_string()).unwrap_or_else(|| "-".into())),
                Cell::from(a.worst.map(|v| v.to_string()).unwrap_or_else(|| "-".into())),
                Cell::from(a.thresh.map(|v| v.to_string()).unwrap_or_else(|| "-".into())),
                Cell::from(a.raw_display.clone()),
                Cell::from(Span::styled(
                    st_label,
                    Style::default().fg(st_color).add_modifier(Modifier::BOLD),
                )),
            ])
        })
        .collect();

    let table = Table::new(
        rows,
        [
            Constraint::Length(5),
            Constraint::Min(26),
            Constraint::Length(6),
            Constraint::Length(7),
            Constraint::Length(8),
            Constraint::Length(22),
            Constraint::Length(7),
        ],
    )
    .header(header)
    .block(
        Block::default()
            .title(format!(
                " S.M.A.R.T. Attributes ({} total — j/k to scroll) ",
                drive.attributes.len()
            ))
            .borders(Borders::ALL)
            .border_style(Style::default().fg(MUTED)),
    );

    f.render_widget(table, area);
}

fn draw_info_tab(f: &mut Frame, area: Rect, drive: &DriveReport) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(10), Constraint::Min(6)])
        .split(area);

    let hw_lines = vec![
        kv_line("Model", &drive.model, Color::White),
        kv_line("Device Path", &drive.device_path, Color::White),
        kv_line("Serial Number", drive.serial.as_deref().unwrap_or("N/A"), Color::White),
        kv_line("Firmware", drive.firmware.as_deref().unwrap_or("N/A"), Color::White),
        kv_line("Interface / Kind", &format!("{} ({})", drive.interface, drive.kind.label()), Color::White),
        kv_line(
            "Capacity",
            &format!(
                "{} / {} ({} bytes)",
                format_bytes(drive.size_bytes),
                format_bytes_decimal(drive.size_bytes),
                drive.size_bytes
            ),
            Color::White,
        ),
        kv_line(
            "Rotation Rate",
            &drive
                .rotation_rate
                .map(|r| format!("{r} RPM"))
                .unwrap_or_else(|| "Solid State / N/A".to_string()),
            Color::White,
        ),
    ];

    let hw = Paragraph::new(hw_lines).block(
        Block::default()
            .title(" Hardware Information ")
            .borders(Borders::ALL)
            .border_style(Style::default().fg(MUTED)),
    );
    f.render_widget(hw, chunks[0]);

    let header = Row::new(vec![
        Cell::from("Partition"),
        Cell::from("Size"),
        Cell::from("FS"),
        Cell::from("Mountpoint"),
        Cell::from("Used"),
        Cell::from("Avail"),
        Cell::from("Usage"),
    ])
    .style(Style::default().fg(ACCENT).add_modifier(Modifier::BOLD));

    let rows: Vec<Row> = drive
        .partitions
        .iter()
        .map(|p| {
            let use_pct_str = p
                .fs_use_pct
                .map(|u| format!("{u:.0}%"))
                .unwrap_or_else(|| "-".into());
            let use_color = match p.fs_use_pct {
                Some(u) if u >= 90.0 => CRIT_COLOR,
                Some(u) if u >= 75.0 => WARN_COLOR,
                Some(_) => OK_COLOR,
                None => MUTED,
            };
            Row::new(vec![
                Cell::from(p.name.clone()),
                Cell::from(format_bytes(p.size_bytes)),
                Cell::from(p.fstype.clone().unwrap_or_else(|| "-".into())),
                Cell::from(p.mountpoint.clone().unwrap_or_else(|| "(unmounted)".into())),
                Cell::from(p.fs_used_bytes.map(format_bytes).unwrap_or_else(|| "-".into())),
                Cell::from(p.fs_avail_bytes.map(format_bytes).unwrap_or_else(|| "-".into())),
                Cell::from(match p.fs_use_pct {
                    Some(u) => {
                        let mut sp = usage_bar(u, 12);
                        sp.push(Span::styled(format!(" {use_pct_str}"), Style::default().fg(use_color)));
                        Line::from(sp)
                    }
                    None => Line::from(Span::styled("-", Style::default().fg(MUTED))),
                }),
            ])
        })
        .collect();

    let part_table = Table::new(
        rows,
        [
            Constraint::Length(14),
            Constraint::Length(10),
            Constraint::Length(8),
            Constraint::Min(16),
            Constraint::Length(10),
            Constraint::Length(10),
            Constraint::Length(18),
        ],
    )
    .header(header)
    .block(
        Block::default()
            .title(format!(" Partitions ({}) ", drive.partitions.len()))
            .borders(Borders::ALL)
            .border_style(Style::default().fg(MUTED)),
    );
    f.render_widget(part_table, chunks[1]);
}

fn draw_live_io_tab(f: &mut Frame, area: Rect, drive: &DriveReport) {
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage(34),
            Constraint::Percentage(33),
            Constraint::Percentage(33),
        ])
        .split(area);

    let temp_data: Vec<u64> = drive.temp_history.iter().copied().collect();
    let temp_title = format!(
        " Temperature History (°C) — Current: {} ",
        drive
            .temperature
            .current_c
            .map(|t| format!("{t:.1} °C"))
            .unwrap_or_else(|| "N/A".into())
    );
    let temp_spark = Sparkline::default()
        .block(
            Block::default()
                .title(temp_title)
                .borders(Borders::ALL)
                .border_style(Style::default().fg(temp_color(drive))),
        )
        .data(&temp_data)
        .max(100)
        .style(Style::default().fg(temp_color(drive)));
    f.render_widget(temp_spark, rows[0]);

    let read_data: Vec<u64> = drive.read_history_kb_s.iter().copied().collect();
    let read_spark = Sparkline::default()
        .block(
            Block::default()
                .title(format!(
                    " Live Read Throughput — {:.2} MiB/s ",
                    drive.current_io.read_mb_s
                ))
                .borders(Borders::ALL)
                .border_style(Style::default().fg(ACCENT)),
        )
        .data(&read_data)
        .style(Style::default().fg(ACCENT));
    f.render_widget(read_spark, rows[1]);

    let write_data: Vec<u64> = drive.write_history_kb_s.iter().copied().collect();
    let write_spark = Sparkline::default()
        .block(
            Block::default()
                .title(format!(
                    " Live Write Throughput — {:.2} MiB/s ",
                    drive.current_io.write_mb_s
                ))
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Magenta)),
        )
        .data(&write_data)
        .style(Style::default().fg(Color::Magenta));
    f.render_widget(write_spark, rows[2]);
}

fn draw_self_tests_tab(f: &mut Frame, area: Rect, drive: &DriveReport) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(4), Constraint::Min(6)])
        .split(area);

    let status_text = if let Some(in_prog) = &drive.self_test_in_progress {
        format!("In progress: {in_prog}   |   Press [r] to refresh progress")
    } else {
        "No self-test currently running. Press [t] to start a Short or Extended S.M.A.R.T. self-test."
            .to_string()
    };

    let banner = Paragraph::new(status_text)
        .wrap(Wrap { trim: true })
        .block(
            Block::default()
                .title(" Self-Test Runner ")
                .borders(Borders::ALL)
                .border_style(Style::default().fg(ACCENT)),
        );
    f.render_widget(banner, chunks[0]);

    if drive.self_tests.is_empty() {
        let p = Paragraph::new("No self-test log entries recorded on this drive yet.")
            .alignment(Alignment::Center)
            .block(
                Block::default()
                    .title(" Self-Test Log ")
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(MUTED)),
            );
        f.render_widget(p, chunks[1]);
        return;
    }

    let header = Row::new(vec![
        Cell::from("#"),
        Cell::from("Type"),
        Cell::from("Status"),
        Cell::from("Lifetime (h)"),
        Cell::from("First Failing LBA"),
    ])
    .style(Style::default().fg(ACCENT).add_modifier(Modifier::BOLD));

    let rows: Vec<Row> = drive
        .self_tests
        .iter()
        .map(|t| {
            let ok = t.status.to_lowercase().contains("without error");
            Row::new(vec![
                Cell::from(t.num.to_string()),
                Cell::from(t.test_type.clone()),
                Cell::from(Span::styled(
                    t.status.clone(),
                    Style::default().fg(if ok { OK_COLOR } else { WARN_COLOR }),
                )),
                Cell::from(
                    t.lifetime_hours
                        .map(|h| h.to_string())
                        .unwrap_or_else(|| "-".into()),
                ),
                Cell::from(t.lba_of_first_error.clone().unwrap_or_else(|| "-".into())),
            ])
        })
        .collect();

    let table = Table::new(
        rows,
        [
            Constraint::Length(4),
            Constraint::Length(22),
            Constraint::Min(28),
            Constraint::Length(14),
            Constraint::Length(18),
        ],
    )
    .header(header)
    .block(
        Block::default()
            .title(" Self-Test Log ")
            .borders(Borders::ALL)
            .border_style(Style::default().fg(MUTED)),
    );
    f.render_widget(table, chunks[1]);
}

fn draw_footer(f: &mut Frame, area: Rect, app: &App) {
    let text = if let Some((msg, _)) = &app.status_banner {
        Line::from(vec![
            Span::styled(" STATUS: ", Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)),
            Span::raw(msg.clone()),
        ])
    } else {
        Line::from(vec![
            key_hint("↑/↓", "Drive"),
            key_hint("1-5/Tab", "Tabs"),
            key_hint("j/k", "Scroll"),
            key_hint("r", "Refresh"),
            key_hint("t", "Self-Test"),
            key_hint("e", "Export"),
            key_hint("q", "Quit"),
        ])
    };

    let footer = Paragraph::new(text).alignment(Alignment::Center);
    f.render_widget(footer, area);
}

fn draw_modal(f: &mut Frame, modal: &Modal) {
    let area = centered_rect(58, 30, f.area());
    f.render_widget(Clear, area);

    match modal {
        Modal::SelfTestPicker { selected } => {
            let options = [SelfTestKind::Short.label(), SelfTestKind::Long.label()];
            let mut lines = vec![
                Line::from("Choose a S.M.A.R.T. self-test to start on the selected drive:"),
                Line::from(""),
            ];
            for (i, label) in options.iter().enumerate() {
                let prefix = if i == *selected { "▶ " } else { "  " };
                let style = if i == *selected {
                    Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(Color::White)
                };
                lines.push(Line::from(Span::styled(format!("{prefix}{label}"), style)));
            }
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                "[Enter] Start   [Esc] Cancel",
                Style::default().fg(MUTED),
            )));

            let p = Paragraph::new(lines).wrap(Wrap { trim: true }).block(
                Block::default()
                    .title(" Run S.M.A.R.T. Self-Test ")
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(ACCENT)),
            );
            f.render_widget(p, area);
        }
        Modal::ExportPicker { selected } => {
            let options = ["Plain Text Report (.txt)", "JSON Report (.json)"];
            let mut lines = vec![
                Line::from("Choose report format to export in the current directory:"),
                Line::from(""),
            ];
            for (i, label) in options.iter().enumerate() {
                let prefix = if i == *selected { "▶ " } else { "  " };
                let style = if i == *selected {
                    Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(Color::White)
                };
                lines.push(Line::from(Span::styled(format!("{prefix}{label}"), style)));
            }
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                "[Enter] Export   [Esc] Cancel",
                Style::default().fg(MUTED),
            )));

            let p = Paragraph::new(lines).wrap(Wrap { trim: true }).block(
                Block::default()
                    .title(" Export Disk Health Report ")
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(ACCENT)),
            );
            f.render_widget(p, area);
        }
        Modal::Notice { title, message } => {
            let lines = vec![
                Line::from(message.clone()),
                Line::from(""),
                Line::from(Span::styled("[Enter/Esc] Close", Style::default().fg(MUTED))),
            ];
            let p = Paragraph::new(lines).wrap(Wrap { trim: true }).block(
                Block::default()
                    .title(format!(" {title} "))
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(ACCENT)),
            );
            f.render_widget(p, area);
        }
    }
}

fn usage_bar(pct: f64, width: usize) -> Vec<Span<'static>> {
    let pct = pct.clamp(0.0, 100.0);
    let filled = ((pct / 100.0 * width as f64).round() as usize).min(width);
    let color = if pct >= 90.0 { CRIT_COLOR } else if pct >= 75.0 { WARN_COLOR } else { OK_COLOR };
    vec![
        Span::styled("█".repeat(filled), Style::default().fg(color)),
        Span::styled("░".repeat(width - filled), Style::default().fg(BAR_EMPTY)),
    ]
}

fn kv_line(k: &str, v: &str, val_color: Color) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!("{k:<16}: "), Style::default().fg(MUTED)),
        Span::styled(v.to_string(), Style::default().fg(val_color)),
    ])
}

fn key_hint(k: &str, label: &str) -> Span<'static> {
    Span::styled(
        format!(" [{k}] {label}  "),
        Style::default().fg(Color::Gray),
    )
}

fn grade_color(grade: HealthGrade) -> Color {
    match grade {
        HealthGrade::Excellent | HealthGrade::Good => OK_COLOR,
        HealthGrade::Fair => WARN_COLOR,
        HealthGrade::Weak | HealthGrade::Critical => CRIT_COLOR,
        HealthGrade::Unknown => MUTED,
    }
}

fn temp_color(drive: &DriveReport) -> Color {
    let Some(t) = drive.temperature.current_c else {
        return MUTED;
    };
    let crit = drive.temperature.critical_c.unwrap_or(75.0);
    let warn = drive.temperature.warning_c.unwrap_or(60.0);
    if t >= crit {
        CRIT_COLOR
    } else if t >= warn {
        WARN_COLOR
    } else {
        OK_COLOR
    }
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn centered_rect(percent_x: u16, percent_y: u16, r: Rect) -> Rect {
    let v = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(r);

    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(v[1])[1]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DriveKind, HealthAssessment, PrivilegeMode, SystemSnapshot, TemperatureInfo};
    use chrono::Local;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use std::collections::VecDeque;

    #[test]
    fn renders_all_tabs_and_modals_without_panic() {
        let drive = DriveReport {
            kname: "nvme0n1".to_string(),
            device_path: "/dev/nvme0n1".to_string(),
            model: "KINGSTON OM8PGP4512Q-AA".to_string(),
            serial: Some("50026B738309D087".to_string()),
            firmware: Some("ELFK0S.6".to_string()),
            interface: "NVME".to_string(),
            kind: DriveKind::Nvme,
            size_bytes: 512_110_190_592,
            rotation_rate: None,
            smart_available: true,
            smart_error: None,
            temperature: TemperatureInfo {
                current_c: Some(32.0),
                warning_c: Some(76.0),
                critical_c: Some(78.0),
                ..Default::default()
            },
            power_on_hours: Some(500),
            power_cycles: Some(50),
            total_written_bytes: Some(2_500_000_000_000),
            total_read_bytes: Some(3_000_000_000_000),
            nvme: None,
            ata: None,
            health: HealthAssessment {
                health_pct: Some(100),
                performance_pct: Some(100),
                grade: HealthGrade::Excellent,
                smart_passed: Some(true),
                estimated_remaining_days: Some(1000),
                summary_lines: vec!["The disk status is PERFECT.".to_string()],
                warnings: vec![],
            },
            attributes: vec![],
            partitions: vec![],
            self_tests: vec![],
            self_test_in_progress: None,
            temp_history: VecDeque::from([30, 31, 32]),
            read_history_kb_s: VecDeque::from([100, 250, 50]),
            write_history_kb_s: VecDeque::from([40, 80, 120]),
            current_io: Default::default(),
        };

        let snap = SystemSnapshot {
            collected_at: Local::now(),
            privilege_mode: PrivilegeMode::Root,
            smartctl_found: true,
            drives: vec![drive],
        };

        let mut app = App::new(snap, None);
        let backend = TestBackend::new(120, 36);
        let mut terminal = Terminal::new(backend).unwrap();

        for tab in Tab::ALL {
            app.active_tab = tab;
            terminal.draw(|f| draw(f, &app)).unwrap();
        }

        app.modal = Some(Modal::SelfTestPicker { selected: 0 });
        terminal.draw(|f| draw(f, &app)).unwrap();

        app.modal = Some(Modal::ExportPicker { selected: 1 });
        terminal.draw(|f| draw(f, &app)).unwrap();

        app.modal = Some(Modal::Notice {
            title: "Done".to_string(),
            message: "Saved.".to_string(),
        });
        terminal.draw(|f| draw(f, &app)).unwrap();
    }
}
