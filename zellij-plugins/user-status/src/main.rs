use std::collections::BTreeMap;
use zellij_tile::prelude::*;

const REPAINT_INTERVAL_SECONDS: f64 = 5.0;

struct UserStatus {
    label: String,
    is_spacer: bool,
}

impl Default for UserStatus {
    fn default() -> Self {
        Self {
            label: "user: ...".into(),
            is_spacer: false,
        }
    }
}

register_plugin!(UserStatus);

impl ZellijPlugin for UserStatus {
    fn load(&mut self, configuration: BTreeMap<String, String>) {
        // Attaching a client can overwrite another client's view with a loading
        // indicator. Both roles need a way to repaint after the initial draw.
        subscribe(&[EventType::Visible, EventType::Timer]);
        set_timeout(0.25);
        self.is_spacer = configuration
            .get("role")
            .is_some_and(|role| role == "spacer");
        if self.is_spacer {
            // A blank strip must never accept focus, request permissions, or run whoami.
            set_selectable(false);
            return;
        }
        // Stay selectable only until Zellij's one-time permission prompt is answered.
        subscribe(&[
            EventType::PermissionRequestResult,
            EventType::RunCommandResult,
        ]);
        request_permission(&[PermissionType::RunCommands]);
    }

    fn update(&mut self, event: Event) -> bool {
        match event {
            Event::Visible(visible) => return visible,
            Event::Timer(_) => {
                // Redraw only: do not poll whoami or request more permissions.
                set_timeout(REPAINT_INTERVAL_SECONDS);
                return true;
            }
            _ => {}
        }
        if self.is_spacer {
            return false;
        }
        match event {
            Event::PermissionRequestResult(status) => {
                set_selectable(false);
                if status == PermissionStatus::Granted {
                    run_command(&["whoami"], BTreeMap::new());
                } else {
                    self.label = "user: denied".into();
                }
                true
            }
            Event::RunCommandResult(exit_code, stdout, _stderr, _context) => {
                self.label = command_label(exit_code, &stdout);
                true
            }
            _ => false,
        }
    }

    fn render(&mut self, rows: usize, cols: usize) {
        if self.is_spacer {
            if rows > 0 && cols > 0 {
                // Emit a space rather than no output, clearing the loading message
                // and keeping the reserved row visibly blank.
                print!("\x1b[1;1H\x1b[0m\x1b[?25l ");
            }
            return;
        }
        if rows > 0 && cols > 1 {
            // Reset the cursor and avoid newlines, wrapping, or terminal escapes
            // from command output. Leave a blank column at either end.
            let label: String = self
                .label
                .chars()
                .filter(|c| c.is_ascii_graphic() || *c == ' ')
                .take(cols.saturating_sub(2))
                .collect();
            print!("\x1b[1;1H\x1b[0m\x1b[?25l {label}");
        }
    }
}

fn command_label(exit_code: Option<i32>, stdout: &[u8]) -> String {
    match (exit_code, std::str::from_utf8(stdout)) {
        (Some(0), Ok(username)) if !username.trim().is_empty() => username.trim().into(),
        _ => "user: error".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_the_host_username_without_a_newline() {
        assert_eq!(command_label(Some(0), b"jason\n"), "jason");
    }

    #[test]
    fn handles_failed_or_empty_command_output() {
        for (code, output) in [
            (Some(1), b"jason".as_slice()),
            (None, b"".as_slice()),
            (Some(0), b"\n".as_slice()),
            (Some(0), b"\xff".as_slice()),
        ] {
            assert_eq!(command_label(code, output), "user: error");
        }
    }
}
