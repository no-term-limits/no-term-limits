//! Minimal top bar replacing zjstatus for custom_layout.kdl: session, mode, tabs,
//! and two periodically refreshed command outputs (pair users, kube context).
//!
//! zjstatus v0.25.0 gets stuck panicking ("cannot recursively acquire mutex")
//! under Zellij 0.44-0.46 and leaves a focusable "ERROR IN PLUGIN" pane. This
//! plugin keeps no global state, caches, or locks of its own.
use std::collections::BTreeMap;
use unicode_width::UnicodeWidthStr;
use zellij_tile::prelude::*;

const ARROW: &str = "\u{e0b0}";
const BLACK: Rgb = (0x00, 0x00, 0x00);
const WHITE: Rgb = (0xff, 0xff, 0xff);
const GRAY: Rgb = (0x8a, 0x8a, 0x8a);
const GREEN: Rgb = (0xaf, 0xff, 0x00);
const MAGENTA: Rgb = (0xff, 0x00, 0xd9);
const ORANGE: Rgb = (0xd7, 0x5f, 0x00);
const DARK_GREEN: Rgb = (0x05, 0x38, 0x07);
const DARK_RED: Rgb = (0x6e, 0x11, 0x01);
// A command that never reports back is retried after this long.
const COMMAND_STALE_SECONDS: f64 = 60.0;

type Rgb = (u8, u8, u8);

#[derive(Clone, Debug, PartialEq)]
struct Segment {
    text: String,
    fg: Option<Rgb>,
    bg: Option<Rgb>,
    bold: bool,
}

fn seg(text: impl Into<String>, fg: Option<Rgb>, bg: Option<Rgb>, bold: bool) -> Segment {
    Segment { text: text.into(), fg, bg, bold }
}

struct Command {
    name: &'static str,
    argv: Vec<String>,
    color: Rgb,
    output: String,
    last_run: Option<f64>,
    in_flight: bool,
}

struct TopBar {
    granted: bool,
    session: String,
    mode: InputMode,
    tabs: Vec<TabInfo>,
    commands: Vec<Command>,
    interval: f64,
    tick: f64,
    clock: f64,
    // Column ranges of rendered tabs, for mouse clicks: (start, end, tab position).
    tab_spans: Vec<(usize, usize, usize)>,
}

impl Default for TopBar {
    fn default() -> Self {
        Self {
            granted: false,
            session: String::new(),
            mode: InputMode::Normal,
            tabs: vec![],
            commands: vec![],
            interval: 10.0,
            tick: 1.0,
            clock: 0.0,
            tab_spans: vec![],
        }
    }
}

register_plugin!(TopBar);

impl ZellijPlugin for TopBar {
    fn load(&mut self, configuration: BTreeMap<String, String>) {
        let argv = |key: &str, default: &str| -> Vec<String> {
            configuration
                .get(key)
                .map(String::as_str)
                .unwrap_or(default)
                .split_whitespace()
                .map(str::to_owned)
                .collect()
        };
        self.commands = vec![
            Command {
                name: "pair_users",
                argv: argv("pair_users_command", "currently_connected_paired_users"),
                color: DARK_GREEN,
                output: String::new(),
                last_run: None,
                in_flight: false,
            },
            Command {
                name: "kn",
                argv: argv("kn_command", "kn_for_prompt"),
                color: DARK_RED,
                output: String::new(),
                last_run: None,
                in_flight: false,
            },
        ];
        self.commands.retain(|c| !c.argv.is_empty());
        if let Some(interval) = configuration.get("command_interval").and_then(|s| s.parse().ok()) {
            self.interval = f64::max(interval, 1.0);
        }
        request_permission(&[
            PermissionType::ReadApplicationState,
            PermissionType::ChangeApplicationState,
            PermissionType::RunCommands,
        ]);
        subscribe(&[
            EventType::ModeUpdate,
            EventType::TabUpdate,
            EventType::Mouse,
            EventType::PermissionRequestResult,
            EventType::RunCommandResult,
            EventType::Timer,
        ]);
    }

    fn update(&mut self, event: Event) -> bool {
        match event {
            Event::ModeUpdate(info) => {
                let session = info.session_name.unwrap_or_default();
                let changed = info.mode != self.mode || session != self.session;
                self.mode = info.mode;
                self.session = session;
                changed
            }
            Event::TabUpdate(tabs) => {
                let changed = tabs != self.tabs;
                self.tabs = tabs;
                changed
            }
            Event::Mouse(mouse) => {
                self.on_mouse(mouse);
                false
            }
            Event::PermissionRequestResult(status) => {
                set_selectable(false);
                self.granted = status == PermissionStatus::Granted;
                if self.granted {
                    self.run_due_commands(0.0);
                    set_timeout(self.tick);
                }
                true
            }
            Event::RunCommandResult(exit_code, stdout, _stderr, context) => {
                let Some(name) = context.get("name") else { return false };
                let Some(command) = self.commands.iter_mut().find(|c| c.name == name) else {
                    return false;
                };
                command.in_flight = false;
                let output = if exit_code == Some(0) { clean(&stdout) } else { String::new() };
                let changed = output != command.output;
                command.output = output;
                changed
            }
            Event::Timer(elapsed) => {
                self.run_due_commands(elapsed);
                set_timeout(self.tick);
                false
            }
            _ => false,
        }
    }

    fn render(&mut self, rows: usize, cols: usize) {
        if rows == 0 || cols == 0 {
            return;
        }
        let (segments, spans) = self.layout(cols);
        self.tab_spans = spans;
        let mut out = String::from("\x1b[1;1H\x1b[0m\x1b[?25l");
        for s in &segments {
            out.push_str(&ansi(s));
        }
        out.push_str("\x1b[0m");
        print!("{out}");
    }
}

impl TopBar {
    fn run_due_commands(&mut self, elapsed: f64) {
        self.clock += elapsed;
        for command in &mut self.commands {
            let wait = if command.in_flight { COMMAND_STALE_SECONDS } else { self.interval };
            let due = command.last_run.map_or(true, |t| self.clock - t >= wait);
            if due {
                let argv: Vec<&str> = command.argv.iter().map(String::as_str).collect();
                let context = BTreeMap::from([("name".to_owned(), command.name.to_owned())]);
                run_command(&argv, context);
                command.last_run = Some(self.clock);
                command.in_flight = true;
            }
        }
    }

    fn on_mouse(&self, mouse: Mouse) {
        let active = self.tabs.iter().find(|t| t.active).map(|t| t.position);
        match mouse {
            Mouse::LeftClick(_, col) => {
                if let Some(&(_, _, pos)) =
                    self.tab_spans.iter().find(|(start, end, _)| (*start..*end).contains(&col))
                {
                    switch_tab_to(pos as u32 + 1);
                }
            }
            Mouse::ScrollUp(_) => {
                if let Some(pos) = active.filter(|p| *p > 0) {
                    switch_tab_to(pos as u32);
                }
            }
            Mouse::ScrollDown(_) => {
                if let Some(pos) = active.filter(|p| p + 1 < self.tabs.len()) {
                    switch_tab_to(pos as u32 + 2);
                }
            }
            _ => {}
        }
    }

    /// Lay out the whole row as segments exactly `cols` wide, plus tab click spans.
    fn layout(&self, cols: usize) -> (Vec<Segment>, Vec<(usize, usize, usize)>) {
        let mut left = vec![seg(format!(" {} ", self.session), Some(WHITE), None, true)];
        let (mode_color, mode_name) = match self.mode {
            InputMode::Locked => (MAGENTA, "Locked".to_owned()),
            InputMode::Normal => (GREEN, "Normal".to_owned()),
            other => (ORANGE, format!("{other:?}")),
        };
        left.push(seg(format!(" {mode_name} "), Some(mode_color), None, true));
        left.push(seg(" ", Some(WHITE), None, true));

        let right = self.right_segments();
        let right_width = width(&right);
        let left_width = width(&left);
        let tab_budget = cols.saturating_sub(left_width + right_width);
        let (tab_segments, spans) = self.tab_segments(tab_budget, left_width);
        left.extend(tab_segments);

        let mut row = left;
        let used = width(&row);
        if used + right_width <= cols {
            row.push(seg(" ".repeat(cols - used - right_width), None, None, false));
            row.extend(right);
        }
        (fit(row, cols), spans)
    }

    fn right_segments(&self) -> Vec<Segment> {
        let mut right = vec![];
        let mut first = true;
        for command in &self.commands {
            if !first {
                right.push(seg(ARROW, Some(GRAY), Some(BLACK), false));
            }
            right.push(seg(ARROW, Some(BLACK), Some(GRAY), false));
            right.push(seg(format!(" {} ", command.output), Some(command.color), Some(GRAY), true));
            first = false;
        }
        right
    }

    fn tab_segments(&self, budget: usize, offset: usize) -> (Vec<Segment>, Vec<(usize, usize, usize)>) {
        let rendered: Vec<Vec<Segment>> = self.tabs.iter().map(tab).collect();
        let widths: Vec<usize> = rendered.iter().map(|t| width(t)).collect();
        let active = self.tabs.iter().position(|t| t.active).unwrap_or(0);

        // Grow a window of tabs outward from the active one while it fits,
        // reserving room for "<- N" / "N ->" markers for hidden tabs.
        let (mut lo, mut hi) = (active, active + 1);
        let marker = |n: usize| if n == 0 { 0 } else { format!(" <-{n} ").width() };
        let fits = |lo: usize, hi: usize| {
            widths[lo..hi].iter().sum::<usize>() + marker(lo) + marker(rendered.len() - hi) <= budget
        };
        if rendered.is_empty() {
            return (vec![], vec![]);
        }
        loop {
            let mut grew = false;
            if hi < rendered.len() && fits(lo, hi + 1) {
                hi += 1;
                grew = true;
            }
            if lo > 0 && fits(lo - 1, hi) {
                lo -= 1;
                grew = true;
            }
            if !grew {
                break;
            }
        }

        let mut out = vec![];
        let mut spans = vec![];
        let mut col = offset;
        if lo > 0 {
            let s = seg(format!(" <-{lo} "), Some(GRAY), None, true);
            col += s.text.width();
            out.push(s);
        }
        for i in lo..hi {
            spans.push((col, col + widths[i], self.tabs[i].position));
            col += widths[i];
            out.extend(rendered[i].iter().cloned());
        }
        if hi < rendered.len() {
            out.push(seg(format!(" {}-> ", rendered.len() - hi), Some(GRAY), None, true));
        }
        (out, spans)
    }
}

fn tab(tab: &TabInfo) -> Vec<Segment> {
    let bg = if tab.active { GREEN } else { GRAY };
    let mut name = format!("{} ", tab.name);
    if tab.is_sync_panes_active {
        name.push_str("\u{e225} ");
    }
    if tab.is_fullscreen_active {
        name.push_str("□ ");
    }
    if tab.are_floating_panes_visible {
        name.push_str("\u{f0248} ");
    }
    vec![
        seg(ARROW, Some(BLACK), Some(bg), false),
        seg(" ", Some(BLACK), Some(bg), false),
        seg(name, Some(BLACK), Some(bg), true),
        seg(ARROW, Some(bg), Some(BLACK), false),
    ]
}

/// Command output as one printable line: no escapes, newlines, or control bytes.
fn clean(stdout: &[u8]) -> String {
    String::from_utf8_lossy(stdout)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !c.is_control())
        .collect()
}

fn width(segments: &[Segment]) -> usize {
    segments.iter().map(|s| s.text.width()).sum()
}

/// Truncate (by display width) so the row never wraps.
fn fit(segments: Vec<Segment>, cols: usize) -> Vec<Segment> {
    let mut out = vec![];
    let mut left = cols;
    for mut s in segments {
        if left == 0 {
            break;
        }
        if s.text.width() > left {
            let mut text = String::new();
            for c in s.text.chars() {
                let w = unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
                if w > left {
                    break;
                }
                left -= w;
                text.push(c);
            }
            s.text = text;
            out.push(s);
            break;
        }
        left -= s.text.width();
        out.push(s);
    }
    out
}

fn ansi(s: &Segment) -> String {
    let mut codes = vec!["0".to_owned()];
    if s.bold {
        codes.push("1".into());
    }
    if let Some((r, g, b)) = s.fg {
        codes.push(format!("38;2;{r};{g};{b}"));
    }
    if let Some((r, g, b)) = s.bg {
        codes.push(format!("48;2;{r};{g};{b}"));
    }
    format!("\x1b[{}m{}", codes.join(";"), s.text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(tabs: usize, active: usize) -> TopBar {
        let mut bar = TopBar::default();
        bar.session = "pair".into();
        bar.tabs = (0..tabs)
            .map(|i| TabInfo {
                position: i,
                name: format!("tab{i}"),
                active: i == active,
                ..Default::default()
            })
            .collect();
        bar
    }

    #[test]
    fn row_is_exactly_the_pane_width() {
        for cols in [1, 10, 40, 80, 220] {
            for active in [0, 3, 6] {
                let (row, _) = bar(7, active).layout(cols);
                assert_eq!(width(&row), cols, "cols={cols} active={active}");
            }
        }
    }

    #[test]
    fn active_tab_is_always_visible_and_clickable() {
        let mut b = bar(7, 6);
        b.commands.push(Command {
            name: "kn",
            argv: vec!["x".into()],
            color: DARK_RED,
            output: "(ctx:ns)".into(),
            last_run: None,
            in_flight: false,
        });
        let (row, spans) = b.layout(60);
        let text: String = row.iter().map(|s| s.text.as_str()).collect();
        assert!(text.contains("tab6"), "{text}");
        assert!(text.contains("<-"), "{text}");
        assert!(text.contains("(ctx:ns)"), "{text}");
        assert!(spans.iter().any(|&(_, _, p)| p == 6));
    }

    #[test]
    fn command_output_is_one_clean_line() {
        assert_eq!(clean(b"alice\nbob \x1b[31m\n"), "alice bob [31m");
    }
}
