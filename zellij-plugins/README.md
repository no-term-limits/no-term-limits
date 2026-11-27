# Zellij plugins

Two small Zellij plugins, prebuilt in `dotfiles_no_term_limits/config/zellij/plugins/`
and linked into `~/.config/zellij/plugins/` by `rcup`. The WASM is
platform-independent; Rust/rustup is only needed to rebuild.

Provisioning runs `bin/zellij_grant_plugin_permissions` after `rcup`. If you only
ran `rcup`, run it once yourself; it records each plugin's permissions in Zellij's
permission cache, so you never see the prompt. Without it, click the plugin's pane
and press `y`. Start a new session to pick up plugin or layout changes.

## top-bar

A one-row top bar: session, mode, and tabs (click or scroll to switch), plus the
output of two commands, rerun every `command_interval` seconds:

```kdl
pane size=1 borderless=true {
    plugin location="file:~/.config/zellij/plugins/top-bar.wasm" {
        pair_users_command "currently_connected_paired_users"
        kn_command "kn_for_prompt"
        command_interval "10"
    }
}
```

Those are the defaults; set a command to `""` to hide it. It needs
`ReadApplicationState`, `ChangeApplicationState`, and `RunCommands`. Its one-row pane
is too small to show Zellij's permission prompt, so a missing grant looks like a
blank bar.

**Why not zjstatus:** Zellij limits each plugin to 16 MB of WASM memory (per the 0.44.0
source) and traps when a plugin exceeds it. With seven tabs, zjstatus v0.25.0 reaches
that limit within seconds: each mode update grows its memory by about 576 KB through
heap fragmentation, though its live heap stays near 1 MB. After the first trap, its
state is corrupt and every event fails ("cannot recursively acquire mutex",
out-of-bounds access), leaving a focusable "ERROR IN PLUGIN" pane. In a 3-minute
stress test on 0.44 (tab switching, attach/detach, new/close tab), zjstatus logged
1,402 panics; top-bar logged none and stayed at 2 MB per instance on 0.44, 0.45.1,
and 0.46.0. See [zjstatus#247](https://github.com/dj95/zjstatus/issues/247).

## user-status

A non-selectable footer showing the session's Unix account, so everyone attached
to a pairing session sees whose machine it is. It runs `whoami` once per instance;
denial shows `user: denied` and command failure shows `user: error`.

```kdl
pane size=16 borderless=true {
    plugin location="file:~/.config/zellij/plugins/user-status.wasm"
}
```

With `role "spacer"`, it is a blank, non-selectable row instead (no commands,
permissions, or focus), for a gap above the footer without pane borders.

It repaints on visibility changes and every five seconds, so another client
attaching doesn't leave stuck loading text. To reload it in a running session:

```sh
plugin="file:$HOME/.config/zellij/plugins/user-status.wasm"
zellij action start-or-reload-plugin "$plugin"
zellij action start-or-reload-plugin --configuration 'role=spacer' "$plugin"
```

To see errors or the permission prompt in a larger window:

```sh
zellij plugin --floating --skip-plugin-cache -- "file:$HOME/.config/zellij/plugins/top-bar.wasm"
```

## Development

```sh
bin/build_zellij_plugins
cargo test --locked --manifest-path zellij-plugins/top-bar/Cargo.toml
cargo test --locked --manifest-path zellij-plugins/user-status/Cargo.toml
```

Both depend on `zellij-tile` 0.44.0 and work on Zellij 0.44 through 0.46.
