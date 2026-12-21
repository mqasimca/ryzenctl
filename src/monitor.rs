//! The interactive view never changes power policy or firmware.
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::{
    Frame,
    layout::{Constraint, Layout},
    style::{Color, Style},
    widgets::{Block, Paragraph, Row, Sparkline, Table},
};
use ryzenctl::{
    cpu,
    firmware::{Firmware, Section},
    telemetry,
};
use std::{
    collections::{BTreeMap, VecDeque},
    io,
    time::{Duration, Instant},
};

struct View {
    snapshot: telemetry::Snapshot,
    threads: BTreeMap<u32, cpu::Thread>,
    history: VecDeque<u64>,
    offset: usize,
    color: bool,
    curve: BTreeMap<u32, String>,
}

fn offsets() -> BTreeMap<u32, String> {
    let mut map = BTreeMap::new();
    if let Ok(settings) = Firmware::detect().and_then(|fw| fw.settings(Some(Section::Curve)))
        && let Some(curve) = settings.sections.get(&Section::Curve)
    {
        for core in cpu::topology().cores {
            if let Some(id) = core.core
                && let Some(ryzenctl::firmware::Value::Number(value)) = curve.get(&id.to_string())
            {
                for cpu in core
                    .threads
                    .split(',')
                    .flat_map(|s| {
                        let (lo, hi) = s.split_once('-').unwrap_or((s, s));
                        let start = lo.parse::<u32>().ok()?;
                        let end = hi.parse::<u32>().ok()?;
                        Some(start..=end)
                    })
                    .flatten()
                {
                    map.insert(cpu, value.to_string());
                }
            }
        }
    }
    map
}

fn reading(value: Option<f64>, unit: &str) -> String {
    value.map_or_else(|| "—".into(), |v| format!("{v:.1}{unit}"))
}

impl View {
    fn draw(&mut self, frame: &mut Frame) {
        let [header, history, body, footer] = Layout::vertical([
            Constraint::Length(3),
            Constraint::Length(4),
            Constraint::Min(2),
            Constraint::Length(1),
        ])
        .areas(frame.area());
        let accent = if self.color {
            Style::new().fg(Color::Cyan)
        } else {
            Style::new()
        };
        let s = &self.snapshot;
        let temp = s.control_temperature();
        let label = format!(
            "  CPU {}    Package {}    X3D {}    EPP {}",
            reading(temp, "°C"),
            reading(s.package_w, " W"),
            s.x3d_preference.as_deref().unwrap_or("—"),
            s.cpu0_epp.as_deref().unwrap_or("—")
        );
        frame.render_widget(
            Paragraph::new(label).block(
                Block::bordered()
                    .title(" ryzenctl  /  read-only ")
                    .style(accent),
            ),
            header,
        );
        let title = format!(
            " Logical CPU load  {}% ",
            self.history.back().copied().unwrap_or(0)
        );
        let data = self.history.make_contiguous();
        frame.render_widget(
            Sparkline::default()
                .block(Block::bordered().title(title))
                .style(accent)
                .max(100)
                .data(
                    &data[data
                        .len()
                        .saturating_sub(history.width.saturating_sub(2) as usize)..],
                ),
            history,
        );
        let visible = body.height.saturating_sub(3) as usize;
        self.offset = self.offset.min(self.threads.len().saturating_sub(visible));
        let rows = self
            .threads
            .iter()
            .skip(self.offset)
            .take(visible)
            .map(|(id, t)| {
                let percent = t.usage_pct.unwrap_or_default();
                let fill = (percent / 5.).round().clamp(0., 20.) as usize;
                let bar = "▰".repeat(fill) + &"·".repeat(20 - fill);
                Row::new(vec![
                    id.to_string(),
                    reading(t.usage_pct, "%"),
                    reading(t.kernel_avg_mhz.or(t.scaling_mhz), ""),
                    reading(t.effective_mhz, ""),
                    t.preferred_rank
                        .map_or_else(|| "—".into(), |v| v.to_string()),
                    self.curve.get(id).cloned().unwrap_or_else(|| "—".into()),
                    bar,
                ])
            });
        let table = Table::new(
            rows,
            [
                Constraint::Length(5),
                Constraint::Length(8),
                Constraint::Length(9),
                Constraint::Length(9),
                Constraint::Length(6),
                Constraint::Length(5),
                Constraint::Min(2),
            ],
        )
        .header(
            Row::new(["CPU", "Usage", "MHz", "Eff MHz", "Rank", "CO", "Activity"])
                .style(accent.bold()),
        )
        .block(Block::bordered().title(" Threads "));
        frame.render_widget(table, body);
        frame.render_widget(
            Paragraph::new(" ↑↓ scroll   q quit   — unavailable   CO stored per physical core"),
            footer,
        );
    }
    fn update(&mut self) {
        self.threads = cpu::sample();
        self.snapshot = telemetry::snapshot();
        let usage: Vec<_> = self.threads.values().filter_map(|t| t.usage_pct).collect();
        if self.history.len() == 512 {
            self.history.pop_front();
        }
        if !usage.is_empty() {
            self.history
                .push_back((usage.iter().sum::<f64>() / usage.len() as f64).round() as u64);
        }
    }
}

pub fn run(period: Duration, count: Option<u64>, plain: bool) -> io::Result<()> {
    let mut view = View {
        snapshot: telemetry::snapshot(),
        threads: BTreeMap::new(),
        history: VecDeque::new(),
        offset: 0,
        color: !plain,
        curve: offsets(),
    };
    ratatui::run(|terminal| {
        let mut remaining = count.unwrap_or(u64::MAX);
        while remaining > 0 {
            let start = Instant::now();
            view.update();
            remaining -= 1;
            loop {
                terminal.draw(|f| view.draw(f))?;
                if remaining == 0 || !event::poll(period.saturating_sub(start.elapsed()))? {
                    break;
                }
                if let Event::Key(k) = event::read()?
                    && k.kind != KeyEventKind::Release
                {
                    match k.code {
                        KeyCode::Char('q') | KeyCode::Esc => return Ok(()),
                        KeyCode::Char('c') if k.modifiers.contains(KeyModifiers::CONTROL) => {
                            return Ok(());
                        }
                        KeyCode::Down | KeyCode::Char('j') => view.offset += 1,
                        KeyCode::Up | KeyCode::Char('k') => {
                            view.offset = view.offset.saturating_sub(1)
                        }
                        _ => {}
                    }
                }
                if start.elapsed() >= period {
                    break;
                }
            }
        }
        Ok(())
    })
}
