use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, List, ListItem, Paragraph, Wrap},
    Frame,
};

use super::{CircuitState, FileStatus, TuiApp, TuiEventKind};

// --- Color Palette (GitHub Dark Dimmed inspired) ---
const BG: Color = Color::Rgb(9, 9, 11);
const PANEL_BG: Color = Color::Rgb(13, 17, 23);
const BORDER: Color = Color::Rgb(48, 54, 61);
const TEXT_MAIN: Color = Color::Rgb(201, 209, 217);
const TEXT_DIM: Color = Color::Rgb(139, 148, 158);
const CYAN: Color = Color::Rgb(88, 166, 255);
const GREEN: Color = Color::Rgb(63, 185, 80);
const YELLOW: Color = Color::Rgb(210, 153, 34);
const RED: Color = Color::Rgb(248, 81, 73);
const MAGENTA: Color = Color::Rgb(188, 140, 255);
const ORANGE: Color = Color::Rgb(219, 109, 40);
const BLUE: Color = Color::Rgb(47, 129, 247);

const LOGO: &str = r"██████╗  ██████╗ █████╗
██╔══██╗██╔════╝██╔══██╗
██████╔╝██║     ███████║
██╔══██╗██║     ██╔══██╗
██║  ██║╚██████╗██║  ██║
╚═╝  ╚═╝ ╚═════╝╚═╝  ╚═╝";

fn panel_block(title: &str, highlight: Color) -> Block<'static> {
    Block::default()
        .title(Span::styled(
            format!(" {title} "),
            Style::default().fg(highlight).add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(BORDER))
        .style(Style::default().bg(PANEL_BG))
}

// --- Main Render Entry ---

pub fn render(f: &mut Frame, app: &TuiApp) {
    let area = f.area();
    f.render_widget(Block::default().style(Style::default().bg(BG)), area);

    let main = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(7), // Header
            Constraint::Min(10),   // Body
            Constraint::Length(3), // Footer
        ])
        .split(area);

    render_header(f, main[0], app);
    render_body(f, main[1], app);
    render_footer(f, main[2], app);
}

// --- Header: Logo + Mission Banner ---

fn render_header(f: &mut Frame, area: Rect, app: &TuiApp) {
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Length(26), Constraint::Min(20)])
        .split(area);

    let logo = Paragraph::new(LOGO).style(
        Style::default()
            .fg(ORANGE)
            .bg(BG)
            .add_modifier(Modifier::BOLD),
    );
    f.render_widget(logo, cols[0]);

    let goal_text = if app.goal.is_empty() {
        "Awaiting instructions..."
    } else {
        &app.goal
    };
    let goal_style = if app.goal.is_empty() {
        Style::default().fg(TEXT_DIM)
    } else {
        Style::default().fg(TEXT_MAIN).add_modifier(Modifier::BOLD)
    };

    let mission = Paragraph::new(vec![
        Line::from(Span::styled(
            " CURRENT MISSION",
            Style::default().fg(TEXT_DIM).add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(Span::styled(format!(" {goal_text}"), goal_style)),
        Line::from(""),
        Line::from(Span::styled(
            format!(" >> RUST CLI AGENT // v{}", env!("CARGO_PKG_VERSION")),
            Style::default().fg(ORANGE),
        )),
    ])
    .style(Style::default().bg(BG));
    f.render_widget(mission, cols[1]);
}

// --- Body: 3-Column Layout ---

fn render_body(f: &mut Frame, area: Rect, app: &TuiApp) {
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Length(28),
            Constraint::Min(30),
            Constraint::Length(42),
        ])
        .split(area);

    render_left_panel(f, cols[0], app);
    render_center_panel(f, cols[1], app);
    render_right_panel(f, cols[2], app);
}

// --- Left Column: Circuit Breaker + Files ---

fn render_left_panel(f: &mut Frame, area: Rect, app: &TuiApp) {
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(9), Constraint::Min(5)])
        .split(area);

    // Circuit Breaker
    let (cb_color, cb_icon, cb_label) = match app.circuit_state {
        CircuitState::Closed => (GREEN, "●", "CLOSED"),
        CircuitState::Open => (RED, "●", "OPEN"),
        CircuitState::HalfOpen => (YELLOW, "●", "HALF-OPEN"),
    };

    let drift_filled = (app.drift_percent as usize / 5).min(20);
    let drift_empty = 20 - drift_filled;

    let cb = Paragraph::new(vec![
        Line::from(""),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(cb_icon, Style::default().fg(cb_color)),
            Span::raw(" "),
            Span::styled(
                cb_label,
                Style::default().fg(cb_color).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(Span::styled(
            "  System Healthy",
            Style::default().fg(TEXT_DIM),
        )),
        Line::from(""),
        Line::from(Span::styled("  Drift:", Style::default().fg(TEXT_DIM))),
        Line::from(vec![
            Span::raw("  "),
            Span::styled("\u{2588}".repeat(drift_filled), Style::default().fg(CYAN)),
            Span::styled("\u{2592}".repeat(drift_empty), Style::default().fg(BORDER)),
            Span::styled(
                format!(" {}%", app.drift_percent),
                Style::default().fg(CYAN),
            ),
        ]),
    ])
    .block(panel_block("CIRCUIT BREAKER", cb_color));
    f.render_widget(cb, rows[0]);

    // Files Touched
    let items: Vec<ListItem> = app
        .files_touched
        .iter()
        .map(|fe| {
            let (marker, color) = match fe.status {
                FileStatus::Read => ("R", BLUE),
                FileStatus::Modified => ("M", YELLOW),
                FileStatus::Created => ("+", GREEN),
            };
            ListItem::new(Line::from(vec![
                Span::styled(
                    format!(" {marker} "),
                    Style::default().fg(color).add_modifier(Modifier::BOLD),
                ),
                Span::raw(&*fe.name),
            ]))
        })
        .collect();

    let files = if items.is_empty() {
        let empty_items = vec![ListItem::new(Line::from(Span::styled(
            " (none yet)",
            Style::default().fg(TEXT_DIM),
        )))];
        List::new(empty_items).block(panel_block("FILES TOUCHED", BORDER))
    } else {
        List::new(items).block(panel_block("FILES TOUCHED", BORDER))
    };
    f.render_widget(files, rows[1]);
}

// --- Center Column: Agent Mind + Verify Strip ---

fn render_center_panel(f: &mut Frame, area: Rect, app: &TuiApp) {
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(8), Constraint::Length(3)])
        .split(area);

    // Agent Mind
    let mut lines: Vec<Line<'_>> = Vec::new();

    lines.push(Line::from(vec![
        Span::raw(" "),
        Span::styled(
            " THOUGHT ",
            Style::default()
                .bg(CYAN)
                .fg(Color::Black)
                .add_modifier(Modifier::BOLD),
        ),
    ]));
    lines.push(Line::from(""));

    for line in app.current_thought.lines() {
        lines.push(Line::from(Span::styled(
            format!(" {line}"),
            Style::default().fg(TEXT_MAIN),
        )));
    }

    if let Some(ref tool) = app.current_tool {
        lines.push(Line::from(""));
        lines.push(Line::from(vec![
            Span::raw(" "),
            Span::styled(
                format!(" EXECUTING: {} ", tool.to_uppercase()),
                Style::default()
                    .bg(YELLOW)
                    .fg(Color::Black)
                    .add_modifier(Modifier::BOLD),
            ),
        ]));
        lines.push(Line::from(""));
        for code_line in app.code_preview.lines().take(10) {
            lines.push(Line::from(Span::styled(
                format!("  {code_line}"),
                Style::default().fg(TEXT_DIM),
            )));
        }
    }

    let mind = Paragraph::new(lines)
        .block(panel_block("AGENT MIND", CYAN))
        .wrap(Wrap { trim: false });
    f.render_widget(mind, rows[0]);

    // Verify strip: two side-by-side boxes
    let strip = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(rows[1]);

    let verify_value = match app.last_verify_pass {
        Some(true) => Span::styled(
            format!(
                "PASS {}",
                if app.verify_detail.is_empty() {
                    ""
                } else {
                    &app.verify_detail
                }
            ),
            Style::default().fg(GREEN).add_modifier(Modifier::BOLD),
        ),
        Some(false) => Span::styled(
            "FAIL",
            Style::default().fg(RED).add_modifier(Modifier::BOLD),
        ),
        None => Span::styled("\u{2014}", Style::default().fg(TEXT_DIM)),
    };

    let verify = Paragraph::new(Line::from(vec![
        Span::styled(" VERIFY: ", Style::default().fg(TEXT_DIM)),
        verify_value,
    ]))
    .block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(BORDER))
            .style(Style::default().bg(PANEL_BG)),
    );
    f.render_widget(verify, strip[0]);

    let autofix = Paragraph::new(Line::from(vec![
        Span::styled(" AUTO-FIX: ", Style::default().fg(TEXT_DIM)),
        Span::styled(
            "ENABLED",
            Style::default().fg(BLUE).add_modifier(Modifier::BOLD),
        ),
    ]))
    .block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(BORDER))
            .style(Style::default().bg(PANEL_BG)),
    );
    f.render_widget(autofix, strip[1]);
}

// --- Right Column: Event Stream ---

fn render_right_panel(f: &mut Frame, area: Rect, app: &TuiApp) {
    let block = panel_block("EVENT STREAM", MAGENTA);
    let inner_height = area.height.saturating_sub(2) as usize; // borders

    // Each event takes 2 lines; show as many as fit
    let max_events = inner_height / 2;
    let start = app.events.len().saturating_sub(max_events);

    let items: Vec<ListItem> = app.events[start..]
        .iter()
        .map(|evt| {
            let (icon, color) = match evt.kind {
                TuiEventKind::System => ("\u{2139}", MAGENTA),   // ℹ
                TuiEventKind::Thought => ("\u{26A1}", CYAN),     // ⚡
                TuiEventKind::ToolCall => ("\u{1F527}", YELLOW), // 🔧
                TuiEventKind::ToolResult => ("\u{2713}", GREEN), // ✓
                TuiEventKind::Error => ("\u{2717}", RED),        // ✗
            };

            ListItem::new(vec![
                Line::from(vec![
                    Span::styled(&*evt.time, Style::default().fg(TEXT_DIM)),
                    Span::styled(" \u{2502} ", Style::default().fg(BORDER)),
                    Span::styled(evt.kind.label(), Style::default().fg(color)),
                ]),
                Line::from(vec![
                    Span::styled(format!("{icon} "), Style::default().fg(color)),
                    Span::raw(&*evt.message),
                ]),
            ])
        })
        .collect();

    let list = List::new(items).block(block);
    f.render_widget(list, area);
}

// --- Footer: Metrics Strip + Input Bar ---

fn render_footer(f: &mut Frame, area: Rect, app: &TuiApp) {
    let footer = Block::default()
        .borders(Borders::TOP)
        .border_style(Style::default().fg(BORDER))
        .style(Style::default().bg(BG));
    let inner = footer.inner(area);
    f.render_widget(footer, area);

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Length(1)])
        .split(inner);

    // Row 0: Metrics
    render_metrics(f, rows[0], app);

    // Row 1: Input
    render_input(f, rows[1], app);
}

fn render_metrics(f: &mut Frame, area: Rect, app: &TuiApp) {
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Length(22), // Provider
            Constraint::Length(14), // Cost
            Constraint::Length(24), // Context gauge
            Constraint::Length(12), // Iteration
            Constraint::Min(0),     // Spacer
        ])
        .split(area);

    // Provider
    let provider = Paragraph::new(Line::from(vec![
        Span::styled(" PRV ", Style::default().fg(TEXT_DIM)),
        Span::styled(
            &*app.provider_name,
            Style::default().fg(MAGENTA).add_modifier(Modifier::BOLD),
        ),
    ]));
    f.render_widget(provider, cols[0]);

    // Cost
    let cost = Paragraph::new(Line::from(vec![
        Span::styled("$ ", Style::default().fg(TEXT_DIM)),
        Span::styled(format!("{:.4}", app.cost), Style::default().fg(GREEN)),
    ]));
    f.render_widget(cost, cols[1]);

    // Context zone (block-character gauge)
    let ctx_ratio = if app.max_tokens > 0 {
        (app.tokens_used as f64 / app.max_tokens as f64).min(1.0)
    } else {
        0.0
    };
    let ctx_color = if ctx_ratio > 0.9 {
        RED
    } else if ctx_ratio > 0.7 {
        ORANGE
    } else {
        GREEN
    };
    let filled = (ctx_ratio * 12.0) as usize;
    let empty = 12 - filled;

    let ctx = Paragraph::new(Line::from(vec![
        Span::styled(" CTX ", Style::default().fg(TEXT_DIM)),
        Span::styled("\u{2588}".repeat(filled), Style::default().fg(ctx_color)),
        Span::styled("\u{2592}".repeat(empty), Style::default().fg(BORDER)),
        Span::styled(
            format!(
                " {:.0}k/{:.0}k",
                app.tokens_used as f64 / 1000.0,
                app.max_tokens as f64 / 1000.0,
            ),
            Style::default().fg(ctx_color),
        ),
    ]));
    f.render_widget(ctx, cols[2]);

    // Iteration
    let iter = Paragraph::new(Line::from(vec![
        Span::styled("IT ", Style::default().fg(TEXT_DIM)),
        Span::styled(
            format!("{}/{}", app.iteration, app.max_iterations),
            Style::default().fg(CYAN),
        ),
    ]));
    f.render_widget(iter, cols[3]);
}

fn render_input(f: &mut Frame, area: Rect, app: &TuiApp) {
    let input_line = Paragraph::new(Line::from(vec![
        Span::styled(
            " \u{279C} ",
            Style::default().fg(GREEN).add_modifier(Modifier::BOLD),
        ),
        Span::raw(&*app.input),
    ]))
    .style(Style::default().bg(Color::Black));
    f.render_widget(input_line, area);

    // Place cursor after input text
    let cursor_x = (area.x + 4 + app.input.len() as u16).min(area.right().saturating_sub(1));
    f.set_cursor_position((cursor_x, area.y));
}

/// Render an approval modal overlay centered on the screen.
pub fn render_approval_modal(f: &mut Frame, tool_name: &str, description: &str) {
    let area = f.area();

    // Center a box roughly 50 wide x 9 tall
    let width = 50u16.min(area.width.saturating_sub(4));
    let height = 9u16.min(area.height.saturating_sub(2));
    let x = (area.width.saturating_sub(width)) / 2;
    let y = (area.height.saturating_sub(height)) / 2;
    let modal_area = Rect::new(x, y, width, height);

    // Clear the background
    f.render_widget(Clear, modal_area);

    let block = Block::default()
        .title(Span::styled(
            " APPROVAL REQUIRED ",
            Style::default().fg(YELLOW).add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(YELLOW))
        .style(Style::default().bg(PANEL_BG));

    let content = Paragraph::new(vec![
        Line::from(""),
        Line::from(vec![
            Span::styled("  Tool: ", Style::default().fg(TEXT_DIM)),
            Span::styled(
                tool_name,
                Style::default().fg(CYAN).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(""),
        Line::from(vec![
            Span::styled("  ", Style::default()),
            Span::styled(
                if description.len() > 44 {
                    format!("{}...", &description[..41])
                } else {
                    description.to_string()
                },
                Style::default().fg(TEXT_MAIN),
            ),
        ]),
        Line::from(""),
        Line::from(vec![
            Span::styled(
                "  [Y]",
                Style::default().fg(GREEN).add_modifier(Modifier::BOLD),
            ),
            Span::styled(" Approve  ", Style::default().fg(TEXT_DIM)),
            Span::styled("[N]", Style::default().fg(RED).add_modifier(Modifier::BOLD)),
            Span::styled(" Deny", Style::default().fg(TEXT_DIM)),
        ]),
    ])
    .block(block);

    f.render_widget(content, modal_area);
}
